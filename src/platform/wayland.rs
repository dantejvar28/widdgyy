// SPDX-FileCopyrightText: 2026 Daniel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Wayland layer-shell host.
//!
//! GTK previously provided three things: a layer-shell window, Pango text and a
//! GStreamer video sink. This module replaces only the window/surface part with
//! `smithay-client-toolkit` + `wgpu`; text uses `cosmic-text` and video is
//! handled by the media module.
//!
//! Fractional scaling: KWin (and other compositors) configure layer surfaces in
//! logical coordinates while advertising a preferred buffer scale through
//! `wp_fractional_scale_v1`. The buffer is allocated in physical pixels and
//! `wp_viewport` maps it back to the logical surface size, which keeps text
//! crisp at 125%/150% without touching CSS layout units.

use std::num::NonZeroU32;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use calloop::EventLoop;
use calloop_wayland_source::WaylandSource;
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_output, wl_region, wl_surface},
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    wp_fractional_scale_v1::{Event as FractionalScaleEvent, WpFractionalScaleV1},
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};

use super::LaunchOptions;
use super::instance::InstanceGuard;
use super::session::{self, LayerKind};
use crate::app::Runtime;
use crate::css::Viewport;
use crate::render::GpuRenderer;

/// Denominator of the fractional-scale protocol: 120 = 1.0.
const FRACTIONAL_SCALE_DENOMINATOR: f64 = 120.0;

/// Bind an optional global. The protocol is not required: wlroots compositors
/// without fractional scale fall back to the integer output scale (or 1.0).
macro_rules! bind_optional {
    ($globals:expr, $qh:expr, $iface:ty) => {{
        use wayland_client::Proxy as _;
        match $globals.bind::<$iface, WaylandState, ()>($qh, 1..=<$iface>::interface().version, ())
        {
            Ok(proxy) => Some(proxy),
            Err(error) => {
                log::debug!("{} unavailable: {error}", <$iface>::interface().name);
                None
            }
        }
    }};
}

pub fn run(options: LaunchOptions) -> Result<()> {
    // Only the GUI path takes the lock: diagnostics commands must stay usable
    // while a wallpaper is running.
    let _instance = InstanceGuard::acquire()?;

    let platform = session::detect_session_platform();
    let layer_kind = options.layer.unwrap_or_else(|| platform.default_layer());
    let namespace = options
        .namespace
        .unwrap_or_else(|| platform.default_namespace().to_string());
    log::info!(
        "platform {platform:?}: layer {layer_kind}, namespace {namespace:?}, instance lock {}",
        _instance.path().display()
    );

    let connection = Connection::connect_to_env()
        .context("cannot connect to Wayland; widdgyy requires a wlr-layer-shell compositor")?;
    let (globals, event_queue) = registry_queue_init(&connection)?;
    let qh = event_queue.handle();

    let compositor_state =
        CompositorState::bind(&globals, &qh).context("wl_compositor is not available")?;
    let layer_shell = LayerShell::bind(&globals, &qh)
        .context("wlr-layer-shell is not available on this compositor")?;
    let output_state = OutputState::new(&globals, &qh);
    let fractional_scale_manager = bind_optional!(&globals, &qh, WpFractionalScaleManagerV1);
    let viewporter = bind_optional!(&globals, &qh, WpViewporter);
    let output_scale = output_scale_hint(&output_state);
    let scale = if viewporter.is_some() {
        output_scale
    } else {
        1.0
    };

    let surface = compositor_state.create_surface(&qh);
    // KWin maps the Background layer onto the same layer as plasmashell's
    // desktop window, so the wallpaper can end up hidden behind it. The Bottom
    // layer is above the Plasma desktop and below normal windows. The "desktop"
    // namespace also makes KWin classify the surface as a desktop window
    // instead of a normal one, so Show Desktop leaves it visible.
    let layer = layer_shell.create_layer_surface(
        &qh,
        surface,
        platform_layer(layer_kind),
        Some(namespace.as_str()),
        None,
    );
    // One viewport and one fractional-scale object per surface. The viewport
    // sets the logical destination, the surface keeps buffer scale 1.
    let viewport = viewporter
        .as_ref()
        .map(|viewporter| viewporter.get_viewport(layer.wl_surface(), &qh, ()));
    let fractional_scale = fractional_scale_manager
        .as_ref()
        .map(|manager| manager.get_fractional_scale(layer.wl_surface(), &qh, ()));
    layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    // An empty input region makes the wallpaper transparent to pointer input:
    // clicks go straight to the desktop below instead of being swallowed.
    let input_region = compositor_state.wl_compositor().create_region(&qh, ());
    layer.wl_surface().set_input_region(Some(&input_region));
    input_region.destroy();
    layer.set_size(0, 0);
    layer.commit();

    let mut runtime = match options.config_path {
        Some(path) => Runtime::new(path, Viewport::default())?,
        None => Runtime::from_default_config(Viewport::default())?,
    };
    runtime.set_scale(scale);

    let logical = (
        runtime.viewport().width as u32,
        runtime.viewport().height as u32,
    );
    let (width, height) = session::physical_size(logical, scale);

    let mut instance_descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    instance_descriptor.backends =
        wgpu::Backends::from_env().unwrap_or(wgpu::Backends::VULKAN | wgpu::Backends::GL);
    instance_descriptor.flags = wgpu::InstanceFlags::from_build_config().with_env();
    let instance = wgpu::Instance::new(instance_descriptor);

    let display_ptr = connection.backend().display_ptr();
    let surface_ptr = layer.wl_surface().id().as_ptr();
    let raw_display_handle = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
        NonNull::new(display_ptr as *mut _).context("Wayland display pointer is null")?,
    ));
    let raw_window_handle = RawWindowHandle::Wayland(WaylandWindowHandle::new(
        NonNull::new(surface_ptr as *mut _).context("Wayland surface pointer is null")?,
    ));
    let wgpu_surface = unsafe {
        instance
            .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(raw_display_handle),
                raw_window_handle,
            })
            .context("creating wgpu surface from the layer surface")?
    };

    let gpu = GpuRenderer::new(&instance, wgpu_surface, width, height, scale)?;

    let mut state = WaylandState {
        registry_state: RegistryState::new(&globals),
        output_state,
        _layer: layer,
        viewport,
        _fractional_scale: fractional_scale,
        preferred_scale: None,
        output_scale,
        scale,
        logical_width: 0,
        logical_height: 0,
        gpu: Some(gpu),
        runtime,
        instance,
        output: None,
        exit: false,
        last_frame: Instant::now(),
    };

    let mut event_loop: EventLoop<WaylandState> = EventLoop::try_new()?;
    WaylandSource::new(connection, event_queue)
        .insert(event_loop.handle())
        .context("integrating the Wayland event queue")?;

    loop {
        let timeout = if state.runtime.needs_animation() {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(200)
        };
        event_loop
            .dispatch(timeout, &mut state)
            .context("dispatching Wayland events")?;
        if state.exit {
            break;
        }
        let now = Instant::now();
        if state.runtime.tick(now) {
            state.render();
        }
    }
    Ok(())
}

fn platform_layer(kind: LayerKind) -> Layer {
    match kind {
        LayerKind::Background => Layer::Background,
        LayerKind::Bottom => Layer::Bottom,
    }
}

/// Integer output scale hint, used only until (or without) fractional scale.
fn output_scale_hint(output_state: &OutputState) -> f64 {
    output_state
        .outputs()
        .filter_map(|output| output_state.info(&output))
        .map(|info| info.scale_factor.max(1) as f64)
        .fold(1.0, f64::max)
}

wayland_client::delegate_noop!(WaylandState: ignore wl_region::WlRegion);
wayland_client::delegate_noop!(WaylandState: ignore WpViewporter);
wayland_client::delegate_noop!(WaylandState: ignore WpViewport);
wayland_client::delegate_noop!(WaylandState: ignore WpFractionalScaleManagerV1);

impl Dispatch<WpFractionalScaleV1, ()> for WaylandState {
    fn event(
        state: &mut Self,
        _proxy: &WpFractionalScaleV1,
        event: <WpFractionalScaleV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let FractionalScaleEvent::PreferredScale { scale } = event {
            state.set_preferred_scale(scale as f64 / FRACTIONAL_SCALE_DENOMINATOR);
        }
    }
}

struct WaylandState {
    registry_state: RegistryState,
    output_state: OutputState,
    /// Per-surface `wp_viewport` (logical destination) when viewporter exists.
    viewport: Option<WpViewport>,
    /// Keep the layer surface alive for the lifetime of the state.
    _layer: LayerSurface,
    /// Per-surface `wp_fractional_scale_v1`; held alive to keep receiving
    /// `preferred_scale`.
    _fractional_scale: Option<WpFractionalScaleV1>,
    /// Scale last advertised by `wp_fractional_scale_v1`, already divided by
    /// 120. Takes priority over `output_scale` whenever it is present.
    preferred_scale: Option<f64>,
    /// Integer fallback from `OutputInfo.scale_factor`.
    output_scale: f64,
    /// Effective CSS-to-physical scale in use.
    scale: f64,
    /// Layer-shell configure size in logical (surface-local) pixels. Zero
    /// until the first configure; no buffer is attached before that.
    logical_width: u32,
    logical_height: u32,
    gpu: Option<GpuRenderer>,
    runtime: Runtime,
    instance: wgpu::Instance,
    /// Output the surface entered, used to pick its integer scale fallback.
    output: Option<wl_output::WlOutput>,
    exit: bool,
    last_frame: Instant,
}

impl WaylandState {
    /// Resolve the scale used for the next buffer.
    ///
    /// Fractional scale wins when advertised. Without viewporter the buffer
    /// can not be larger than the surface, so the previous 1:1 behaviour is
    /// kept instead of cropping an integer-scaled buffer.
    fn effective_scale(&self) -> f64 {
        if self.viewport.is_none() {
            return 1.0;
        }
        self.preferred_scale.unwrap_or(self.output_scale).max(0.1)
    }

    fn set_preferred_scale(&mut self, scale: f64) {
        if !scale.is_finite() || scale <= 0.0 {
            return;
        }
        self.preferred_scale = Some(scale);
        self.apply_scale_if_changed();
    }

    fn apply_scale_if_changed(&mut self) {
        if self.logical_width == 0 || self.logical_height == 0 {
            return;
        }
        if (self.effective_scale() - self.scale).abs() < 1e-4 {
            return;
        }
        self.apply_geometry(self.logical_width, self.logical_height);
    }

    /// Resize the runtime (logical) and renderer (physical) for a configure.
    fn apply_geometry(&mut self, logical_width: u32, logical_height: u32) {
        self.logical_width = logical_width;
        self.logical_height = logical_height;
        let scale = self.effective_scale();
        let (physical_width, physical_height) =
            session::physical_size((logical_width, logical_height), scale);
        if let Some(viewport) = &self.viewport {
            viewport.set_destination(logical_width as i32, logical_height as i32);
        }
        self.scale = scale;
        self.runtime.set_scale(scale);
        self.runtime.resize(logical_width, logical_height);
        if let Some(gpu) = &mut self.gpu {
            gpu.resize(physical_width, physical_height, scale);
        }
        log::debug!(
            "layer configure: logical {logical_width}x{logical_height}, \
             scale {scale:.3}, physical {physical_width}x{physical_height}"
        );
        self.render();
    }

    fn refresh_output_scale(&mut self) {
        let mut fallback = None;
        let mut selected = None;
        for output in self.output_state.outputs() {
            let Some(info) = self.output_state.info(&output) else {
                continue;
            };
            let scale = info.scale_factor.max(1) as f64;
            if self.output.as_ref() == Some(&output) {
                selected = Some(scale);
                break;
            }
            fallback.get_or_insert(scale);
        }
        if let Some(scale) = selected.or(fallback)
            && (scale - self.output_scale).abs() > 1e-6
        {
            self.output_scale = scale;
            if self.preferred_scale.is_none() {
                self.apply_scale_if_changed();
            }
        }
    }

    fn render(&mut self) {
        if self.logical_width == 0 || self.logical_height == 0 {
            return;
        }
        let plan = self.runtime.prepare_frame();
        let Some(gpu) = &mut self.gpu else {
            return;
        };
        if plan.fast || plan.compose {
            if plan.overlay_updated
                && let Err(error) = gpu.render_overlay(self.runtime.overlay_scene())
            {
                log::error!("overlay render failed: {error:#}");
            }
            if plan.overlay_updated
                && !self.runtime.shadow_items().is_empty()
                && let Err(error) = gpu.render_shadow_mask(self.runtime.shadow_mask())
            {
                log::error!("shadow mask render failed: {error:#}");
            }
            if plan.overlay_updated
                && self.runtime.backdrop_radius().is_some()
                && let Err(error) = gpu.render_backdrop_mask(self.runtime.backdrop_mask())
            {
                log::error!("backdrop mask render failed: {error:#}");
            }
            if plan.shadows_updated
                && let Err(error) =
                    gpu.render_shadows(self.runtime.shadow_items(), self.runtime.shadow_region())
            {
                log::error!("shadow render failed: {error:#}");
            }
            if let Err(error) = gpu.render_composite(
                plan.video.as_ref(),
                self.runtime.backdrop_radius(),
                self.runtime.backdrop_region(),
            ) {
                log::error!("video composite failed: {error:#}");
            }
        } else if plan.filtered {
            if let Err(error) = gpu.render_layers(self.runtime.render_layers()) {
                log::error!("filtered render failed: {error:#}");
            }
        } else if let Err(error) = gpu.render(self.runtime.overlay_scene()) {
            log::error!("render failed: {error:#}");
        }
        self.last_frame = Instant::now();
    }
}

impl Drop for WaylandState {
    fn drop(&mut self) {
        // The wgpu surface references the wl_surface owned by the layer. Drop
        // it first so no texture is alive when the layer goes away.
        self.gpu.take();
        let _ = &self.instance;
    }
}

impl CompositorHandler for WaylandState {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        // Fallback path only; fractional scale is authoritative when present.
        if self.preferred_scale.is_some() {
            return;
        }
        let scale = new_factor.max(1) as f64;
        if (scale - self.output_scale).abs() < 1e-6 {
            return;
        }
        self.output_scale = scale;
        self.apply_scale_if_changed();
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        self.output = Some(output.clone());
        self.refresh_output_scale();
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        if self.output.as_ref() == Some(output) {
            self.output = None;
            self.refresh_output_scale();
        }
    }
}

impl OutputHandler for WaylandState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.refresh_output_scale();
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.refresh_output_scale();
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.refresh_output_scale();
    }
}

impl LayerShellHandler for WaylandState {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _layer: &LayerSurface) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let fallback_width = if self.logical_width > 0 {
            self.logical_width
        } else {
            self.runtime.viewport().width.max(1.0) as u32
        };
        let fallback_height = if self.logical_height > 0 {
            self.logical_height
        } else {
            self.runtime.viewport().height.max(1.0) as u32
        };
        let width = NonZeroU32::new(configure.new_size.0)
            .map(NonZeroU32::get)
            .unwrap_or(fallback_width);
        let height = NonZeroU32::new(configure.new_size.1)
            .map(NonZeroU32::get)
            .unwrap_or(fallback_height);
        self.apply_geometry(width, height);
    }
}

impl ProvidesRegistryState for WaylandState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

delegate_registry!(WaylandState);
smithay_client_toolkit::delegate_dispatch2!(WaylandState);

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
//!
//! Multi-output: one layer surface, runtime, renderer, viewport and
//! fractional-scale object per output, keyed by `OutputInfo::id` (the wl_output
//! global name). `--output NAME` restricts surface creation to one output.
//! Outputs are created from `OutputHandler::new_output`, updated in place by
//! `update_output` (hotplug, mode and scale changes) and removed by
//! `output_destroyed` or a layer-shell `closed` event.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::PathBuf;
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
    output::{OutputHandler, OutputInfo, OutputState},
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

use super::instance::InstanceGuard;
use super::session::{self, LayerKind};
use super::{LaunchOptions, OutputFilter, should_create_surface};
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
    // while a wallpaper is running. The lock is per process, not per output.
    let _instance = InstanceGuard::acquire()?;

    let platform = session::detect_session_platform();
    let layer_kind = options.layer.unwrap_or_else(|| platform.default_layer());
    let namespace = options
        .namespace
        .unwrap_or_else(|| platform.default_namespace().to_string());
    let output_filter = OutputFilter::new(options.output.clone());
    log::info!(
        "platform {platform:?}: layer {layer_kind}, namespace {namespace:?}, output {}, instance lock {}",
        output_filter.name().unwrap_or("all"),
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

    let mut instance_descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    instance_descriptor.backends =
        wgpu::Backends::from_env().unwrap_or(wgpu::Backends::VULKAN | wgpu::Backends::GL);
    instance_descriptor.flags = wgpu::InstanceFlags::from_build_config().with_env();
    let instance = wgpu::Instance::new(instance_descriptor);

    let mut state = WaylandState {
        registry_state: RegistryState::new(&globals),
        output_state,
        compositor_state,
        layer_shell,
        viewporter,
        fractional_scale_manager,
        // KWin maps the Background layer onto the same layer as plasmashell's
        // desktop window, so the wallpaper can end up hidden behind it. The
        // Bottom layer is above the Plasma desktop and below normal windows.
        // The "desktop" namespace also makes KWin classify the surface as a
        // desktop window, so Show Desktop leaves it visible.
        layer: platform_layer(layer_kind),
        namespace,
        config_path: options.config_path,
        output_filter,
        outputs: HashMap::new(),
        instance,
        exit: false,
        warned_missing_output: false,
    };

    let mut event_loop: EventLoop<WaylandState> = EventLoop::try_new()?;
    WaylandSource::new(connection, event_queue)
        .insert(event_loop.handle())
        .context("integrating the Wayland event queue")?;

    loop {
        // Outputs are discovered through the first dispatch: OutputState binds
        // the wl_output globals, and `new_output` arrives after their initial
        // information is complete.
        let timeout = if state
            .outputs
            .values()
            .any(|output| output.runtime.needs_animation())
        {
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
        state.warn_if_output_missing();
        let now = Instant::now();
        for output in state.outputs.values_mut() {
            if output.runtime.tick(now) {
                output.render();
            }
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
fn output_scale_hint(info: &OutputInfo) -> f64 {
    info.scale_factor.max(1) as f64
}

wayland_client::delegate_noop!(WaylandState: ignore wl_region::WlRegion);
wayland_client::delegate_noop!(WaylandState: ignore WpViewporter);
wayland_client::delegate_noop!(WaylandState: ignore WpViewport);
wayland_client::delegate_noop!(WaylandState: ignore WpFractionalScaleManagerV1);

impl Dispatch<WpFractionalScaleV1, u32> for WaylandState {
    fn event(
        state: &mut Self,
        _proxy: &WpFractionalScaleV1,
        event: <WpFractionalScaleV1 as Proxy>::Event,
        output_id: &u32,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let FractionalScaleEvent::PreferredScale { scale } = event
            && let Some(output) = state.outputs.get_mut(output_id)
        {
            output.set_preferred_scale(scale as f64 / FRACTIONAL_SCALE_DENOMINATOR);
        }
    }
}

/// One layer surface and everything that belongs to it.
///
/// The map key in [`WaylandState::outputs`] is `OutputInfo::id`, the unique
/// global name of the wl_output. Wayland proxy types are not used as keys
/// because they are not `Hash`; their ids are stable for the output lifetime.
struct OutputSurface {
    /// `OutputInfo::id` of the output this surface was created for.
    id: u32,
    /// Last advertised wl_output name (`HDMI-A-1`, ...), used for logs and the
    /// `--output` filter.
    name: Option<String>,
    /// Output passed to `create_layer_surface`, kept so `update_output` can
    /// match by proxy when a compositor reuses ids.
    output: Option<wl_output::WlOutput>,
    /// Output the surface most recently entered. Mirrored setups can report
    /// several; the last one is only used for the integer scale fallback.
    entered: Option<wl_output::WlOutput>,
    /// Declared before `layer`: the renderer targets the wl_surface owned by
    /// the layer, so it must be dropped first. `destroy()` also clears it
    /// explicitly before an output is removed from the map.
    gpu: Option<GpuRenderer>,
    layer: LayerSurface,
    /// Per-surface `wp_viewport` (logical destination) when viewporter exists.
    viewport: Option<WpViewport>,
    /// Per-surface `wp_fractional_scale_v1`; held alive to keep receiving
    /// `preferred_scale`.
    fractional_scale: Option<WpFractionalScaleV1>,
    /// Scale last advertised by `wp_fractional_scale_v1`, already divided by
    /// 120. Takes priority over `fallback_scale` whenever it is present.
    preferred_scale: Option<f64>,
    /// Integer fallback from `OutputInfo.scale_factor`.
    fallback_scale: f64,
    /// Effective CSS-to-physical scale in use.
    scale: f64,
    /// Layer-shell configure size in logical (surface-local) pixels. Zero
    /// until the first configure; no buffer is attached before that.
    logical_width: u32,
    logical_height: u32,
    /// Buffer size in physical pixels, `round(logical * scale)`.
    physical_width: u32,
    physical_height: u32,
    runtime: Runtime,
    /// True once the compositor sent the first layer configure.
    configured: bool,
    last_frame: Instant,
}

impl OutputSurface {
    fn label(&self) -> String {
        self.name
            .clone()
            .unwrap_or_else(|| format!("output-{}", self.id))
    }

    /// Resolve the scale used for the next buffer.
    ///
    /// Fractional scale wins when advertised. Without viewporter the buffer
    /// can not be larger than the surface, so the previous 1:1 behaviour is
    /// kept instead of cropping an integer-scaled buffer.
    fn effective_scale(&self) -> f64 {
        if self.viewport.is_none() {
            return 1.0;
        }
        self.preferred_scale.unwrap_or(self.fallback_scale).max(0.1)
    }

    fn set_preferred_scale(&mut self, scale: f64) {
        if !scale.is_finite() || scale <= 0.0 {
            return;
        }
        self.preferred_scale = Some(scale);
        self.apply_scale_if_changed();
    }

    /// Integer fallback path: `scale_factor_changed`, `update_output`, or a
    /// surface entering an output. Ignored while fractional scale is present.
    fn set_fallback_scale(&mut self, scale: f64) {
        if !scale.is_finite() || scale <= 0.0 {
            return;
        }
        if (scale - self.fallback_scale).abs() < 1e-6 {
            return;
        }
        self.fallback_scale = scale;
        if self.preferred_scale.is_none() {
            self.apply_scale_if_changed();
        }
    }

    fn refresh_fallback(&mut self, output_state: &OutputState) {
        let scale = self
            .entered
            .as_ref()
            .or(self.output.as_ref())
            .and_then(|output| output_state.info(output))
            .map(|info| output_scale_hint(&info));
        if let Some(scale) = scale {
            self.set_fallback_scale(scale);
        }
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
        self.configured = true;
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
        self.physical_width = physical_width;
        self.physical_height = physical_height;
        log::debug!(
            "layer configure for {:?}: logical {logical_width}x{logical_height}, \
             scale {scale:.3}, physical {}x{}",
            self.label(),
            self.physical_width,
            self.physical_height
        );
        self.render();
    }

    fn render(&mut self) {
        if !self.configured || self.logical_width == 0 || self.logical_height == 0 {
            return;
        }
        let plan = self.runtime.prepare_frame();
        let label = self.label();
        let Some(gpu) = &mut self.gpu else {
            return;
        };
        if plan.fast || plan.compose {
            if plan.overlay_updated
                && let Err(error) = gpu.render_overlay(self.runtime.overlay_scene())
            {
                log::error!("overlay render failed on {label:?}: {error:#}");
            }
            if plan.overlay_updated
                && !self.runtime.shadow_items().is_empty()
                && let Err(error) = gpu.render_shadow_mask(self.runtime.shadow_mask())
            {
                log::error!("shadow mask render failed on {label:?}: {error:#}");
            }
            if plan.overlay_updated
                && self.runtime.backdrop_radius().is_some()
                && let Err(error) = gpu.render_backdrop_mask(self.runtime.backdrop_mask())
            {
                log::error!("backdrop mask render failed on {label:?}: {error:#}");
            }
            if plan.shadows_updated
                && let Err(error) =
                    gpu.render_shadows(self.runtime.shadow_items(), self.runtime.shadow_region())
            {
                log::error!("shadow render failed on {label:?}: {error:#}");
            }
            if let Err(error) = gpu.render_composite(
                plan.video.as_ref(),
                plan.image.as_ref(),
                self.runtime.backdrop_radius(),
                self.runtime.backdrop_region(),
            ) {
                log::error!("video composite failed on {label:?}: {error:#}");
            }
        } else if plan.filtered {
            if let Err(error) = gpu.render_layers(self.runtime.render_layers()) {
                log::error!("filtered render failed on {label:?}: {error:#}");
            }
        } else if let Err(error) = gpu.render(self.runtime.overlay_scene()) {
            log::error!("render failed on {label:?}: {error:#}");
        }
        self.last_frame = Instant::now();
    }

    /// Drop the GPU resources before the layer surface.
    fn destroy(&mut self) {
        self.gpu.take();
    }
}

struct WaylandState {
    registry_state: RegistryState,
    output_state: OutputState,
    compositor_state: CompositorState,
    layer_shell: LayerShell,
    viewporter: Option<WpViewporter>,
    fractional_scale_manager: Option<WpFractionalScaleManagerV1>,
    layer: Layer,
    namespace: String,
    /// Shared by every output runtime; also selects the config in `--output`
    /// mode (the full config is loaded once per output).
    config_path: Option<PathBuf>,
    output_filter: OutputFilter,
    /// One entry per output, keyed by `OutputInfo::id`.
    outputs: HashMap<u32, OutputSurface>,
    /// Shared wgpu instance. Each output owns its own device and renderer.
    instance: wgpu::Instance,
    exit: bool,
    warned_missing_output: bool,
}

impl WaylandState {
    /// Create the layer surface, runtime and renderer for one output.
    fn create_output_surface(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        output: &wl_output::WlOutput,
    ) {
        let Some(info) = self.output_state.info(output) else {
            log::debug!("output has no information yet; waiting for update_output");
            return;
        };
        if !should_create_surface(
            &self.outputs,
            &info.id,
            &self.output_filter,
            info.name.as_deref(),
        ) {
            if self.output_filter.accepts(info.name.as_deref()) {
                log::debug!("output {} already has a surface", info.id);
            } else {
                log::debug!(
                    "skipping output {:?} (id {}): --output {:?}",
                    info.name,
                    info.id,
                    self.output_filter.name()
                );
            }
            return;
        }
        let label = info
            .name
            .clone()
            .unwrap_or_else(|| format!("output-{}", info.id));
        // TODO(multi-output): a shared config watcher and shared image/GIF
        // cache would avoid one inotify watch and one full decode per output.
        // Media stays per output because each output owns a Runtime and its
        // own video pipeline; see docs/Architecture & Memory.md for the cost.
        match self.build_output_surface(conn, qh, output, &info) {
            Ok(surface) => {
                log::info!(
                    "created layer surface for output {label:?} (id {}, scale {:.2}, viewporter {}, fractional scale {})",
                    info.id,
                    surface.scale,
                    surface.viewport.is_some(),
                    surface.fractional_scale.is_some()
                );
                self.outputs.insert(info.id, surface);
                self.warned_missing_output = false;
            }
            Err(error) => {
                log::error!("cannot create surface for output {label:?}: {error:#}");
            }
        }
    }

    fn build_output_surface(
        &self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        output: &wl_output::WlOutput,
        info: &OutputInfo,
    ) -> Result<OutputSurface> {
        let surface = self.compositor_state.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            self.layer,
            Some(self.namespace.as_str()),
            Some(output),
        );
        // One viewport and one fractional-scale object per surface. The viewport
        // sets the logical destination, the surface keeps buffer scale 1.
        let viewport = self
            .viewporter
            .as_ref()
            .map(|viewporter| viewporter.get_viewport(layer.wl_surface(), qh, ()));
        let fractional_scale = self
            .fractional_scale_manager
            .as_ref()
            .map(|manager| manager.get_fractional_scale(layer.wl_surface(), qh, info.id));
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        // An empty input region makes the wallpaper transparent to pointer
        // input: clicks go straight to the desktop below instead of being
        // swallowed.
        let input_region = self.compositor_state.wl_compositor().create_region(qh, ());
        layer.wl_surface().set_input_region(Some(&input_region));
        input_region.destroy();
        layer.set_size(0, 0);
        layer.commit();

        let mut runtime = match &self.config_path {
            Some(path) => Runtime::new(path, Viewport::default())?,
            None => Runtime::from_default_config(Viewport::default())?,
        };
        let scale = if viewport.is_some() {
            output_scale_hint(info)
        } else {
            1.0
        };
        runtime.set_scale(scale);

        let logical = (
            runtime.viewport().width as u32,
            runtime.viewport().height as u32,
        );
        let (width, height) = session::physical_size(logical, scale);

        let wgpu_surface = create_wgpu_surface(&self.instance, conn, &layer)?;
        let gpu = GpuRenderer::new(&self.instance, wgpu_surface, width, height, scale)?;

        Ok(OutputSurface {
            id: info.id,
            name: info.name.clone(),
            output: Some(output.clone()),
            entered: None,
            gpu: Some(gpu),
            layer,
            viewport,
            fractional_scale,
            preferred_scale: None,
            fallback_scale: output_scale_hint(info),
            scale,
            logical_width: 0,
            logical_height: 0,
            physical_width: width,
            physical_height: height,
            runtime,
            configured: false,
            last_frame: Instant::now(),
        })
    }

    /// Log once when `--output` names an output that has not appeared yet.
    fn warn_if_output_missing(&mut self) {
        if !self.output_filter.is_active()
            || !self.outputs.is_empty()
            || self.warned_missing_output
            || self.output_state.outputs().next().is_none()
        {
            return;
        }
        let available: Vec<String> = self
            .output_state
            .outputs()
            .filter_map(|output| self.output_state.info(&output)?.name)
            .collect();
        if let Some(message) = self.output_filter.waiting_message(&available) {
            log::warn!("{message}; waiting for it to appear");
            self.warned_missing_output = true;
        }
    }

    fn remove_output(&mut self, key: u32) -> bool {
        let Some(mut surface) = self.outputs.remove(&key) else {
            return false;
        };
        let label = surface.label();
        let idle = surface.last_frame.elapsed();
        surface.destroy();
        drop(surface);
        log::info!(
            "removed layer surface for output {label:?} ({} output(s) left, last frame {idle:.0?} ago)",
            self.outputs.len()
        );
        true
    }
}

/// Create the wgpu surface that targets the layer's wl_surface.
fn create_wgpu_surface(
    instance: &wgpu::Instance,
    conn: &Connection,
    layer: &LayerSurface,
) -> Result<wgpu::Surface<'static>> {
    let display_ptr = conn.backend().display_ptr();
    let surface_ptr = layer.wl_surface().id().as_ptr();
    let raw_display_handle = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
        NonNull::new(display_ptr as *mut _).context("Wayland display pointer is null")?,
    ));
    let raw_window_handle = RawWindowHandle::Wayland(WaylandWindowHandle::new(
        NonNull::new(surface_ptr as *mut _).context("Wayland surface pointer is null")?,
    ));
    unsafe {
        instance
            .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(raw_display_handle),
                raw_window_handle,
            })
            .context("creating wgpu surface from the layer surface")
    }
}

impl Drop for WaylandState {
    fn drop(&mut self) {
        // HashMap drop order is unspecified. Clear every renderer first so no
        // wgpu surface outlives the wl_surface owned by its layer.
        for output in self.outputs.values_mut() {
            output.destroy();
        }
    }
}

impl CompositorHandler for WaylandState {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        // Fallback path only; fractional scale is authoritative when present.
        let Some(output) = self
            .outputs
            .values_mut()
            .find(|output| output.layer.wl_surface() == surface)
        else {
            return;
        };
        output.set_fallback_scale(new_factor.max(1) as f64);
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
        surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        let output_state = &self.output_state;
        if let Some(surface) = self
            .outputs
            .values_mut()
            .find(|candidate| candidate.layer.wl_surface() == surface)
        {
            surface.entered = Some(output.clone());
            surface.refresh_fallback(output_state);
        }
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        let output_state = &self.output_state;
        if let Some(surface) = self
            .outputs
            .values_mut()
            .find(|candidate| candidate.layer.wl_surface() == surface)
            && surface.entered.as_ref() == Some(output)
        {
            surface.entered = None;
            surface.refresh_fallback(output_state);
        }
    }
}

impl OutputHandler for WaylandState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.create_output_surface(conn, qh, &output);
    }

    fn update_output(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let Some(info) = self.output_state.info(&output) else {
            return;
        };
        let Some(surface) = self.outputs.get_mut(&info.id) else {
            // Startup outputs normally arrive through `new_output`; retry here
            // if that event was missed or the surface failed to build earlier.
            self.create_output_surface(conn, qh, &output);
            return;
        };
        surface.name = info.name.clone();
        // A new mode/scale may arrive without a new layer configure. The
        // integer fallback is applied here only when no fractional-scale event
        // is in charge; a configure normally follows and resizes anyway.
        surface.set_fallback_scale(output_scale_hint(&info));
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        // The output is still registered when this handler runs, so its id is
        // available. Match the stored proxy as a fallback for odd compositors.
        let key = self
            .output_state
            .info(&output)
            .map(|info| info.id)
            .or_else(|| {
                self.outputs
                    .values()
                    .find(|surface| {
                        surface.output.as_ref() == Some(&output)
                            || surface.entered.as_ref() == Some(&output)
                    })
                    .map(|surface| surface.id)
            });
        match key {
            Some(key) => {
                self.remove_output(key);
            }
            None => log::debug!("destroyed output does not own a surface"),
        }
    }
}

impl LayerShellHandler for WaylandState {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, layer: &LayerSurface) {
        let key = self
            .outputs
            .iter()
            .find(|(_, output)| output.layer == *layer)
            .map(|(key, _)| *key);
        if let Some(key) = key {
            self.remove_output(key);
        }
        // A closed surface is final: exit when no output remains. With
        // `--output NAME` and no matching output yet the map is intentionally
        // empty and this handler never runs, so the process keeps waiting.
        if self.outputs.is_empty() {
            log::info!("all outputs closed; exiting");
            self.exit = true;
        }
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let Some(output) = self
            .outputs
            .values_mut()
            .find(|output| output.layer == *layer)
        else {
            log::warn!("configure for an unknown layer surface");
            return;
        };
        let fallback_width = if output.logical_width > 0 {
            output.logical_width
        } else {
            output.runtime.viewport().width.max(1.0) as u32
        };
        let fallback_height = if output.logical_height > 0 {
            output.logical_height
        } else {
            output.runtime.viewport().height.max(1.0) as u32
        };
        let width = NonZeroU32::new(configure.new_size.0)
            .map(NonZeroU32::get)
            .unwrap_or(fallback_width);
        let height = NonZeroU32::new(configure.new_size.1)
            .map(NonZeroU32::get)
            .unwrap_or(fallback_height);
        output.apply_geometry(width, height);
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

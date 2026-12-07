// Modules
pub mod animation;
pub mod config;
pub mod export;
pub mod import;
pub mod rendering;
pub mod snapshot;
pub mod strokecontent;
pub mod visual_debug;

// Re-exports
pub use animation::Animation;
pub use config::EngineConfig;
pub use config::EngineConfigShared;
pub use export::ExportPrefs;
pub use import::ImportPrefs;
pub use snapshot::EngineSnapshot;
pub use strokecontent::{LayeredStroke, StrokeContent};

// Imports
use crate::Image;
use crate::document::Layout;
use crate::pens::PenMode;
use crate::pens::{Pen, PenStyle};
use crate::store::StrokeKey;
use crate::store::render_comp::{self, RenderCompState};
use crate::strokes::content::GeneratedContentImages;
use crate::strokes::textstroke::{TextAttribute, TextStyle};
use crate::{Camera, Document, DrawableOnDoc, PenHolder, StrokeStore};
use crate::{SelectionCollision, WidgetFlags};
use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use futures::channel::{mpsc, oneshot};
use p2d::bounding_volume::{Aabb, BoundingVolume};
use p2d::math::Vector2;
use rnote_compose::eventresult::EventPropagation;
use rnote_compose::ext::AabbExt;
use rnote_compose::penevent::{PenEvent, ShortcutKey};
use rnote_compose::shapes::Shapeable;
use rnote_compose::{Color, SplitOrder};
use serde::{Deserialize, Serialize};
use snapshot::Snapshotable;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Instant;
use tracing::error;

/// An immutable view into the engine, excluding the penholder.
#[derive(Debug)]
pub struct EngineView<'a> {
    pub tasks_tx: EngineTaskSender,
    pub config: &'a EngineConfig,
    pub document: &'a Document,
    pub store: &'a StrokeStore,
    pub camera: &'a Camera,
    #[cfg(feature = "ui")]
    pub audioplayer: &'a Option<crate::AudioPlayer>,
    pub animation: &'a Animation,
}

/// Constructs an `EngineView` from an identifier containing an `Engine` instance.
#[macro_export]
macro_rules! engine_view {
    ($engine:ident) => {
        $crate::engine::EngineView {
            tasks_tx: $engine.tasks_tx.clone(),
            config: &$engine.config.read(),
            document: &$engine.document,
            store: &$engine.store,
            camera: &$engine.camera,
            #[cfg(feature = "ui")]
            audioplayer: &$engine.audioplayer,
            animation: &$engine.animation,
        }
    };
}

/// A mutable view into the engine, excluding the penholder.
#[derive(Debug)]
pub struct EngineViewMut<'a> {
    pub tasks_tx: EngineTaskSender,
    pub config: &'a mut EngineConfig,
    pub document: &'a mut Document,
    pub store: &'a mut StrokeStore,
    pub camera: &'a mut Camera,
    #[cfg(feature = "ui")]
    pub audioplayer: &'a mut Option<crate::AudioPlayer>,
    pub animation: &'a mut Animation,
}

/// Constructs an `EngineViewMut` from an identifier containing an `Engine` instance.
#[macro_export]
macro_rules! engine_view_mut {
    ($engine:ident) => {
        $crate::engine::EngineViewMut {
            tasks_tx: $engine.tasks_tx.clone(),
            config: &mut $engine.config.write(),
            document: &mut $engine.document,
            store: &mut $engine.store,
            camera: &mut $engine.camera,
            #[cfg(feature = "ui")]
            audioplayer: &mut $engine.audioplayer,
            animation: &mut $engine.animation,
        }
    };
}

impl EngineViewMut<'_> {
    // Converts itself to the immutable view.
    pub(crate) fn as_im<'m>(&'m self) -> EngineView<'m> {
        EngineView::<'m> {
            tasks_tx: self.tasks_tx.clone(),
            config: self.config,
            document: self.document,
            store: self.store,
            camera: self.camera,
            #[cfg(feature = "ui")]
            audioplayer: self.audioplayer,
            animation: self.animation,
        }
    }
}

#[derive(Debug, Clone)]
/// An engine task, usually coming from a spawned thread and to be processed with [Engine::handle_engine_task].
pub enum EngineTask {
    /// Replace the images for rendering of the given stroke.
    ///
    /// The state of the render component should be set **before** spawning a thread, generating images and sending this task,
    /// to avoid spawning large amounts of already outdated rendering tasks when checking the render component's state on resize/zooming, etc. .
    UpdateStrokeWithImages {
        /// The stroke key.
        key: StrokeKey,
        /// The generated images.
        images: GeneratedContentImages,
        /// The image scale-factor the render task was using while generating the images.
        image_scale: f64,
    },
    /// Appends the images to the rendering of the given stroke.
    ///
    /// The state of the render component should be set **before** spawning a thread, generating images and sending this task,
    /// to avoid spawning large amounts of already outdated rendering tasks when checking the render component's state on resize/zooming, etc. .
    AppendImagesToStroke {
        /// The stroke key
        key: StrokeKey,
        /// The generated images
        images: GeneratedContentImages,
    },
    /// Requests that the typewriter cursor should be blinked/toggled
    BlinkTypewriterCursor,
    /// Change the permanent zoom to the given value
    Zoom(f64),
    /// Indicates that the application is quitting. Sent to quit the handler which receives the tasks.
    Quit,
}

#[derive(Debug, Clone)]
pub struct EngineTaskSender(mpsc::UnboundedSender<EngineTask>);

impl EngineTaskSender {
    pub fn send(&self, task: EngineTask) {
        if let Err(e) = self.0.unbounded_send(task) {
            let err = format!("{e:?}");
            error!(
                "Failed to send engine task {:?}, Err: {err}",
                e.into_inner()
            );
        }
    }
}

#[derive(Debug)]
pub struct EngineTaskReceiver(mpsc::UnboundedReceiver<EngineTask>);

impl EngineTaskReceiver {
    pub fn recv(&mut self) -> futures::stream::Next<'_, UnboundedReceiver<EngineTask>> {
        self.0.next()
    }
}

/// The engine.
#[derive(Debug, Serialize, Deserialize)]
#[serde(default, rename = "engine")]
pub struct Engine {
    #[serde(rename = "config")]
    pub(crate) config: EngineConfigShared,
    #[serde(rename = "document")]
    pub document: Document,
    #[serde(rename = "store")]
    pub store: StrokeStore,
    #[serde(rename = "camera")]
    pub camera: Camera,
    #[serde(rename = "penholder")]
    pub penholder: PenHolder,

    #[cfg(feature = "ui")]
    #[serde(skip)]
    audioplayer: Option<crate::AudioPlayer>,
    #[serde(skip)]
    pub animation: Animation,
    // the task sender. Must not be modified, only cloned.
    #[serde(skip)]
    tasks_tx: EngineTaskSender,
    #[serde(skip)]
    tasks_rx: Option<EngineTaskReceiver>,
    // Background rendering
    #[serde(skip)]
    background_tile_image: Option<Image>,
    #[cfg(feature = "ui")]
    #[serde(skip)]
    background_rendernodes: Vec<gtk4::gsk::RenderNode>,
    // Origin indicator rendering
    #[serde(skip)]
    origin_indicator_image: Option<Image>,
    #[cfg(feature = "ui")]
    #[serde(skip)]
    origin_indicator_rendernode: Option<gtk4::gsk::RenderNode>,
}

impl Default for Engine {
    fn default() -> Self {
        let (tasks_tx, tasks_rx) = futures::channel::mpsc::unbounded::<EngineTask>();

        Self {
            config: EngineConfigShared(Arc::new(RwLock::new(EngineConfig::default()))),
            document: Document::default(),
            store: StrokeStore::default(),
            camera: Camera::default(),
            penholder: PenHolder::default(),

            #[cfg(feature = "ui")]
            audioplayer: None,
            animation: Animation::default(),
            tasks_tx: EngineTaskSender(tasks_tx),
            tasks_rx: Some(EngineTaskReceiver(tasks_rx)),
            background_tile_image: None,
            #[cfg(feature = "ui")]
            background_rendernodes: Vec::default(),
            origin_indicator_image: None,
            #[cfg(feature = "ui")]
            origin_indicator_rendernode: None,
        }
    }
}

impl Engine {
    pub(crate) const STROKE_BOUNDS_INTERSECTION_TOLERANCE: f64 = 1e-3;

    pub fn install_config(
        &mut self,
        config: &EngineConfigShared,
        data_dir: Option<PathBuf>,
    ) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();

        let pen_sounds = config.read().pen_sounds;

        self.config = config.clone();
        self.set_pen_sounds(pen_sounds, data_dir);

        widget_flags |= self
            .penholder
            .reinstall_pen_current_style(&mut engine_view_mut!(self));
        widget_flags |= self.doc_resize_to_fit_content();
        widget_flags.redraw = true;
        widget_flags.refresh_ui = true;
        widget_flags
    }

    pub fn engine_tasks_tx(&self) -> EngineTaskSender {
        self.tasks_tx.clone()
    }

    pub fn take_engine_tasks_rx(&mut self) -> Option<EngineTaskReceiver> {
        self.tasks_rx.take()
    }

    /// Whether pen sounds are enabled.
    pub fn pen_sounds(&self) -> bool {
        self.config.read().pen_sounds
    }

    /// Enables/disables the pen sounds.
    ///
    /// If pen sound should be enabled, the pkg data dir must be provided.
    pub fn set_pen_sounds(&mut self, pen_sounds: bool, pkg_data_dir: Option<PathBuf>) {
        self.config.write().pen_sounds = pen_sounds;

        #[cfg(feature = "ui")]
        {
            if pen_sounds {
                if let Some(pkg_data_dir) = pkg_data_dir {
                    // Only create and init a new audioplayer if it does not already exist
                    if self.audioplayer.is_none() {
                        self.audioplayer = match crate::AudioPlayer::new_init(pkg_data_dir) {
                            Ok(audioplayer) => Some(audioplayer),
                            Err(e) => {
                                error!(
                                    "Creating a new audioplayer failed while enabling pen sounds, Err: {e:?}"
                                );
                                None
                            }
                        }
                    }
                }
            } else {
                self.audioplayer.take();
            }
        }
        #[cfg(not(feature = "ui"))]
        {
            let _ = pkg_data_dir;
        }
    }

    pub fn optimize_epd(&self) -> bool {
        self.config.read().optimize_epd
    }

    /// Takes a snapshot of the current state.
    pub fn take_snapshot(&self) -> EngineSnapshot {
        let mut store_history_entry = self.store.create_history_entry();

        // Remove all trashed strokes
        let trashed_keys = store_history_entry
            .trash_components
            .iter()
            .filter_map(|(key, trash_comp)| if trash_comp.trashed { Some(key) } else { None })
            .collect::<Vec<StrokeKey>>();

        for key in trashed_keys {
            Arc::make_mut(&mut store_history_entry.stroke_components).remove(key);
        }

        let mut pdf_sources = std::collections::BTreeMap::new();
        for stroke in store_history_entry.stroke_components.values() {
            if let crate::strokes::Stroke::BitmapImage(b) = stroke.as_ref()
                && let Some(ref src) = b.pdf_source
                && let Some(bytes) = src.resolved_bytes()
            {
                let key = format!("{:016x}", src.doc_hash);
                pdf_sources.entry(key).or_insert_with(|| {
                    base64::Engine::encode(
                        &base64::engine::general_purpose::STANDARD,
                        bytes.as_slice(),
                    )
                });
            }
        }

        EngineSnapshot {
            document: self.document.extract_snapshot_data(),
            camera: self.camera.extract_snapshot_data(),
            stroke_components: Arc::clone(&store_history_entry.stroke_components),
            chrono_components: Arc::clone(&store_history_entry.chrono_components),
            chrono_counter: store_history_entry.chrono_counter,
            pdf_sources,
        }
    }

    /// Imports an engine snapshot. A save file should always be loaded with this method.
    pub fn load_snapshot(&mut self, mut snapshot: EngineSnapshot) -> WidgetFlags {
        if !snapshot.pdf_sources.is_empty() {
            let mut decoded_docs = std::collections::HashMap::new();
            for (hex_hash, b64) in &snapshot.pdf_sources {
                if let Ok(doc_hash) = u64::from_str_radix(hex_hash, 16)
                    && let Ok(raw) =
                        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64)
                {
                    let arc_raw = Arc::new(raw);
                    crate::strokes::bitmapimage::register_pdf_doc_bytes(
                        doc_hash,
                        Arc::clone(&arc_raw),
                    );
                    decoded_docs.insert(doc_hash, arc_raw);
                }
            }
            if !decoded_docs.is_empty() {
                for stroke in Arc::make_mut(&mut snapshot.stroke_components).values_mut() {
                    if matches!(
                        stroke.as_ref(),
                        crate::strokes::Stroke::BitmapImage(b) if b.pdf_source.is_some()
                    ) {
                        if let crate::strokes::Stroke::BitmapImage(b) = Arc::make_mut(stroke)
                            && let Some(ref mut src) = b.pdf_source
                            && let Some(bytes) = decoded_docs.get(&src.doc_hash)
                        {
                            src.pdf_bytes = Some(Arc::clone(bytes));
                        }
                    }
                }
            }
        }
        self.document = snapshot.document.extract_snapshot_data();
        self.camera = snapshot.camera.extract_snapshot_data();
        let mut widget_flags = self.store.import_from_snapshot(&snapshot)
            | self.doc_resize_autoexpand()
            | self.current_pen_update_state()
            | self.background_rendering_regenerate()
            | self.update_content_rendering_current_viewport();
        widget_flags.refresh_ui = true;
        widget_flags.view_modified = true;
        widget_flags
    }

    /// Records the current store state and saves it as a history entry.
    pub fn record(&mut self, now: Instant) -> WidgetFlags {
        self.store.record(now)
    }

    /// Update the state of the latest history entry with the current document state.
    pub fn update_latest_history_entry(&mut self, now: Instant) -> WidgetFlags {
        self.store.update_latest_history_entry(now)
    }

    /// Undo the latest changes.
    pub fn undo(&mut self, now: Instant) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if matches!(self.penholder.current_pen_im(), crate::pens::Pen::Brush(_))
            && self.penholder.progress() == rnote_compose::penevent::PenProgress::InProgress
        {
            let (_, cancel_flags) = self.penholder.handle_pen_event(
                PenEvent::Cancel,
                None,
                now,
                &mut engine_view_mut!(self),
            );
            widget_flags |= cancel_flags;
        }
        widget_flags
            | self.store.undo(now)
            | self.doc_resize_autoexpand()
            | self.current_pen_update_state()
            | self.update_rendering_current_viewport()
    }

    /// Redo the latest changes.
    pub fn redo(&mut self, now: Instant) -> WidgetFlags {
        self.store.redo(now)
            | self.doc_resize_autoexpand()
            | self.current_pen_update_state()
            | self.update_rendering_current_viewport()
    }

    pub fn can_undo(&self) -> bool {
        self.store.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.store.can_redo()
    }

    // Clears the entire engine.
    pub fn clear(&mut self) -> WidgetFlags {
        self.store.clear() | self.current_pen_update_state() | self.return_to_origin(None)
    }

    /// Handle a received task from tasks_rx.
    /// Returns [WidgetFlags] to indicate what needs to be updated in the UI.
    ///
    /// An example of how to use it:
    /// ```rust, ignore
    ///
    /// glib::spawn_future_local(clone!(@weak canvas, @weak appwindow => async move {
    ///    let mut task_rx = canvas.engine_mut().regenerate_channel();
    ///
    ///    loop {
    ///        if let Some(task) = task_rx.next().await {
    ///            let (widget_flags, quit) = canvas.engine_mut().handle_engine_task(task);
    ///            canvas.emit_handle_widget_flags(widget_flags);
    ///
    ///            if quit {
    ///                break;
    ///            }
    ///        }
    ///    }
    /// }));
    /// ```
    pub fn handle_engine_task(&mut self, task: EngineTask) -> (WidgetFlags, bool) {
        let mut widget_flags = WidgetFlags::default();
        let mut quit = false;

        match task {
            EngineTask::UpdateStrokeWithImages {
                key,
                images,
                image_scale,
            } => {
                if let Some(state) = self.store.render_comp_state(key) {
                    match state {
                        RenderCompState::Complete | RenderCompState::ForViewport(_) => {
                            // The rendering was already regenerated in the meantime,
                            // so we just discard the render task result
                        }
                        RenderCompState::BusyRenderingInTask => {
                            if (self.camera.image_scale()
                                - render_comp::RENDER_IMAGE_SCALE_TOLERANCE
                                ..self.camera.image_scale()
                                    + render_comp::RENDER_IMAGE_SCALE_TOLERANCE)
                                .contains(&image_scale)
                            {
                                // Only when the image scale is roughly the same as when the render task was started,
                                // the new images are considered valid and can replace the old.
                                self.store.replace_rendering_with_images(key, images);
                            }
                            widget_flags.redraw = true;
                        }
                        RenderCompState::Dirty => {
                            // If the state was flagged dirty in the meantime,
                            // it is expected that retriggering rendering will be handled elsewhere
                        }
                    }
                }
            }
            EngineTask::AppendImagesToStroke { key, images } => {
                self.store.append_rendering_images(key, images);
                widget_flags.redraw = true;
            }
            EngineTask::BlinkTypewriterCursor => {
                if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
                    typewriter.toggle_cursor_visibility();
                    widget_flags.redraw = true;
                }
            }
            EngineTask::Zoom(zoom) => {
                widget_flags |= self.camera.zoom_temporarily_to(1.0) | self.camera.zoom_to(zoom);

                let all_strokes = self.store.stroke_keys_unordered();
                self.store.set_rendering_dirty_for_strokes(&all_strokes);
                widget_flags |= self.doc_resize_autoexpand()
                    | self.background_rendering_regenerate()
                    | self.update_rendering_current_viewport();
            }
            EngineTask::Quit => {
                widget_flags |= self.set_active(false);
                quit = true;
            }
        }

        (widget_flags, quit)
    }

    /// Handle a pen event.
    pub fn handle_pen_event(
        &mut self,
        event: PenEvent,
        pen_mode: Option<PenMode>,
        now: Instant,
    ) -> (EventPropagation, WidgetFlags) {
        self.penholder
            .handle_pen_event(event, pen_mode, now, &mut engine_view_mut!(self))
    }

    /// Handle a pressed shortcut key.
    pub fn handle_pressed_shortcut_key(
        &mut self,
        shortcut_key: ShortcutKey,
        now: Instant,
    ) -> (EventPropagation, WidgetFlags) {
        self.penholder
            .handle_pressed_shortcut_key(shortcut_key, now, &mut engine_view_mut!(self))
    }

    /// Change the pen style.
    pub fn change_pen_style(&mut self, new_style: PenStyle) -> WidgetFlags {
        self.penholder
            .change_style(new_style, &mut engine_view_mut!(self))
    }

    /// Change the pen style (temporary) override.
    pub fn change_pen_style_override(
        &mut self,
        new_style_override: Option<PenStyle>,
    ) -> WidgetFlags {
        self.penholder
            .change_style_override(new_style_override, &mut engine_view_mut!(self))
    }

    /// Change the pen mode. Relevant for stylus input.
    pub fn change_pen_mode(&mut self, pen_mode: PenMode) -> WidgetFlags {
        self.penholder
            .change_pen_mode(pen_mode, &mut engine_view_mut!(self))
    }

    /// Reinstall the pen in the current style.
    pub fn reinstall_pen_current_style(&mut self) -> WidgetFlags {
        self.penholder
            .reinstall_pen_current_style(&mut engine_view_mut!(self))
    }

    /// Set the engine active or inactive.
    pub fn set_active(&mut self, active: bool) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if active {
            widget_flags |= self.reinstall_pen_current_style()
                | self.background_rendering_regenerate()
                | self.update_content_rendering_current_viewport();
            widget_flags.view_modified = true;
        } else {
            widget_flags |= self.clear_rendering() | self.penholder.deinit_current_pen();
        }
        widget_flags
    }

    /// Generate bounds for each page on the document which contains content.
    pub fn pages_bounds_w_content(&self, split_order: SplitOrder) -> Vec<Aabb> {
        let doc_bounds = self.document.bounds();
        let keys = self.store.stroke_keys_as_rendered();

        let strokes_bounds = self.store.strokes_bounds(&keys);

        let pages_bounds = doc_bounds
            .split_extended_origin_aligned(self.document.config.format.size(), split_order)
            .into_iter()
            .filter(|page_bounds| {
                // Filter the pages out that don't intersect with any stroke
                strokes_bounds.iter().any(|stroke_bounds| {
                    stroke_bounds.intersects_w_tolerance(
                        page_bounds,
                        Self::STROKE_BOUNDS_INTERSECTION_TOLERANCE,
                    )
                })
            })
            .collect::<Vec<Aabb>>();

        if pages_bounds.is_empty() {
            // If no page has content, return the origin page
            vec![Aabb::new(Vector2::ZERO, self.document.config.format.size())]
        } else {
            pages_bounds
        }
    }

    /// Generates bounds which contain all pages on the doc with content, extended to fit the current format.
    pub fn bounds_w_content_extended(&self) -> Option<Aabb> {
        let pages_bounds = self.pages_bounds_w_content(SplitOrder::default());

        if pages_bounds.is_empty() {
            return None;
        }

        Some(
            pages_bounds
                .into_iter()
                .fold(Aabb::new_invalid(), |prev, next| prev.merged(&next)),
        )
    }

    /// First zoom temporarily and then permanently after a timeout.
    ///
    /// Repeated calls to this function reset the timeout.
    pub fn zoom_w_timeout(&mut self, zoom: f64) -> WidgetFlags {
        self.camera.zoom_w_timeout(zoom, self.tasks_tx.clone())
    }

    pub fn set_scale_factor(&mut self, scale_factor: f64) -> WidgetFlags {
        self.store
            .set_rendering_dirty_for_strokes(&self.store.stroke_keys_as_rendered());
        self.camera.set_scale_factor(scale_factor)
            | self.background_rendering_regenerate()
            | self.update_content_rendering_current_viewport()
    }

    /// Resizes the doc to the format and to fit all strokes.
    ///
    /// Background rendering then needs to be updated.
    pub fn doc_resize_to_fit_content(&mut self) -> WidgetFlags {
        let widget_flags = self
            .document
            .resize_to_fit_content(&self.store, &self.camera);
        widget_flags | self.update_rendering_current_viewport()
    }

    pub fn return_to_origin(&mut self, parent_width: Option<f64>) -> WidgetFlags {
        let zoom = self.camera.zoom();
        let new_offset = if let Some(parent_width) = parent_width {
            if self.document.config.format.width() * zoom <= parent_width {
                Vector2::new(
                    (self.document.config.format.width() * 0.5 * zoom) - parent_width * 0.5,
                    -Document::SHADOW_WIDTH * zoom,
                )
            } else {
                // If the zoomed format width is larger than the displayed surface, we zoom to a fixed origin
                Vector2::new(
                    -Document::SHADOW_WIDTH * zoom,
                    -Document::SHADOW_WIDTH * zoom,
                )
            }
        } else {
            Vector2::new(
                -Document::SHADOW_WIDTH * zoom,
                -Document::SHADOW_WIDTH * zoom,
            )
        };
        self.camera_set_offset_expand(new_offset)
    }

    /// Maximum number of pages that are considered for page navigation (thumbnails, go-to-page).
    pub const NAVIGATION_PAGES_MAX: usize = 1000;

    /// Bounds of the pages of the document, used for page navigation (e.g. page thumbnails).
    ///
    /// For fixed-size and continuous layouts this returns all pages of the document,
    /// including empty ones. For (semi-)infinite layouts only pages with content are returned.
    pub fn doc_navigation_pages_bounds(&self) -> Vec<Aabb> {
        let pages = match self.document.config.layout {
            Layout::FixedSize | Layout::ContinuousVertical => {
                self.document.pages_bounds(SplitOrder::default())
            }
            Layout::SemiInfinite | Layout::Infinite => {
                self.pages_bounds_w_content(SplitOrder::default())
            }
        };
        let mut pages = if pages.is_empty() {
            self.pages_bounds_w_content(SplitOrder::default())
        } else {
            pages
        };
        pages.truncate(Self::NAVIGATION_PAGES_MAX);
        pages
    }

    /// The index of the page in `pages_bounds` that occupies the largest area of the current viewport.
    pub fn current_page_index(&self, pages_bounds: &[Aabb]) -> Option<usize> {
        let viewport = self.camera.viewport();
        pages_bounds
            .iter()
            .enumerate()
            .filter_map(|(i, page)| {
                let mins = page.mins.max(viewport.mins);
                let maxs = page.maxs.min(viewport.maxs);
                let extents = maxs - mins;
                if extents[0] > 0.0 && extents[1] > 0.0 {
                    Some((i, extents[0] * extents[1]))
                } else {
                    None
                }
            })
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(i, _)| i)
    }

    /// Move the camera so that the top of the given page is at the top of the viewport.
    ///
    /// The page is horizontally centered when it fits into the viewport.
    pub fn camera_go_to_page(&mut self, page_bounds: Aabb) -> WidgetFlags {
        let zoom = self.camera.total_zoom();
        let viewport_size = self.camera.size();
        let page_width = page_bounds.extents()[0] * zoom;
        let x = if page_width <= viewport_size[0] {
            (page_bounds.mins[0] + page_bounds.extents()[0] * 0.5) * zoom - viewport_size[0] * 0.5
        } else {
            (page_bounds.mins[0] - Document::SHADOW_WIDTH) * zoom
        };
        let y = (page_bounds.mins[1] - Document::SHADOW_WIDTH) * zoom;
        let mut widget_flags = self.camera_set_offset_expand(Vector2::new(x, y));
        widget_flags |= self.update_rendering_current_viewport();
        widget_flags.view_modified = true;
        widget_flags.redraw = true;
        widget_flags
    }

    /// Move the camera so that `center` (in document coordinates) is centered in the viewport,
    /// clamped to surface bounds, and update viewport rendering immediately.
    pub fn camera_center_at(&mut self, center: Vector2) -> WidgetFlags {
        let zoom = self.camera.total_zoom();
        let viewport_size = self.camera.size();
        let target_offset = center * zoom - viewport_size * 0.5;
        let mut widget_flags = self.camera_set_offset_expand(target_offset);
        widget_flags |= self.update_rendering_current_viewport();
        widget_flags.view_modified = true;
        widget_flags.redraw = true;
        widget_flags
    }

    /// Generate thumbnails for the given pages, rendered in parallel on a background thread pool.
    ///
    /// `width_px` is the pixel width of the generated thumbnails.
    pub fn gen_pages_thumbnails(
        &self,
        pages_bounds: Vec<Aabb>,
        width_px: f64,
    ) -> oneshot::Receiver<Vec<Option<Image>>> {
        use rayon::prelude::*;

        let (oneshot_sender, oneshot_receiver) = oneshot::channel::<Vec<Option<Image>>>();
        let background = self.document.config.background;
        let pages_content = pages_bounds
            .into_iter()
            .map(|bounds| {
                let keys = self
                    .store
                    .stroke_keys_as_rendered_intersecting_bounds(bounds);
                self.store
                    .fetch_stroke_content(&keys)
                    .with_background(background)
                    .with_bounds(bounds)
            })
            .collect::<Vec<StrokeContent>>();

        rayon::spawn(move || {
            let thumbnails = pages_content
                .into_par_iter()
                .map(|content| {
                    let bounds = content.bounds()?;
                    let page_width = bounds.extents()[0];
                    if page_width <= 0.0 {
                        return None;
                    }
                    let image_scale = (width_px / page_width).clamp(0.01, 4.0);
                    match Image::gen_with_cairo(
                        |cairo_cx| {
                            content.draw_to_cairo(cairo_cx, true, true, false, 0.0, image_scale)
                        },
                        bounds,
                        image_scale,
                    ) {
                        Ok(image) => Some(image),
                        Err(e) => {
                            error!("Generating page thumbnail failed, Err: {e:?}");
                            None
                        }
                    }
                })
                .collect::<Vec<Option<Image>>>();
            if oneshot_sender.send(thumbnails).is_err() {
                error!(
                    "Sending page thumbnails to receiver failed. Receiver already dropped."
                );
            }
        });

        oneshot_receiver
    }

    /// Resize the doc when in autoexpanding layouts. called e.g. when finishing a new stroke.
    ///
    /// Background rendering then needs to be updated.
    pub fn doc_resize_autoexpand(&mut self) -> WidgetFlags {
        let widget_flags = self.document.resize_autoexpand(&self.store, &self.camera);
        widget_flags | self.update_rendering_current_viewport()
    }

    /// Expand the doc to the camera when in autoexpanding layouts. called e.g. when dragging with touch.
    ///
    /// Background and content rendering then need to be updated.
    pub fn doc_expand_autoexpand(&mut self) -> WidgetFlags {
        self.document.expand_autoexpand(&self.camera, &self.store)
    }

    /// Add a page to the document when in fixed size layout.
    ///
    /// Document layout must be set to fixed-size.
    pub fn doc_add_page_fixed_size(&mut self) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if self.document.add_page_fixed_size() {
            widget_flags |= self.update_rendering_current_viewport();
            widget_flags.resize = true;
        }
        widget_flags
    }

    /// Remove a page from the document when in fixed size layout.
    ///
    /// Document layout must be set to fixed-size.
    pub fn doc_remove_page_fixed_size(&mut self) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if self.document.remove_page_fixed_size() {
            self.store.set_trashed_keys(
                &self
                    .store
                    .keys_below_y(self.document.y + self.document.height),
                true,
            );
            widget_flags |= self.record(Instant::now()) | self.update_rendering_current_viewport();
            widget_flags.resize = true;
        }
        widget_flags
    }

    /// Update the viewport offset of the camera, clamped to mins and maxs values depending on the document layout.
    ///
    /// Background and content rendering then need to be updated.
    pub fn camera_set_offset(&mut self, offset: Vector2) -> WidgetFlags {
        self.camera.set_offset(offset, &self.document)
    }

    /// Update the viewport offset of the camera, clamped to mins and maxs values depending on the document layout.
    ///
    /// Expands the document when in autoexpanding layouts.
    ///
    /// Background and content rendering then need to be updated.
    pub fn camera_set_offset_expand(&mut self, offset: Vector2) -> WidgetFlags {
        let widget_flags = self.camera.set_offset(offset, &self.document);
        widget_flags | self.doc_expand_autoexpand()
    }

    /// Update the viewport size of the camera.
    ///
    /// Background and content rendering then need to be updated.
    pub fn camera_set_size(&mut self, size: Vector2) -> WidgetFlags {
        self.camera.set_size(size)
    }

    /// The minimum and maximum surface bounds (document including overshoot) in surface coordinate space.
    pub fn camera_surface_mins_maxs(&self) -> (Vector2, Vector2) {
        self.camera.surface_mins_maxs(&self.document)
    }

    /// Update the current pen with the current engine state.
    ///
    /// Needs to be called when the engine state was changed outside of pen events.
    /// ( e.g. trash all strokes, set strokes selected, etc. )
    pub fn current_pen_update_state(&mut self) -> WidgetFlags {
        self.penholder
            .current_pen_update_state(&mut engine_view_mut!(self))
    }

    /// Fetch clipboard content from the current pen.
    #[allow(clippy::type_complexity)]
    pub fn fetch_clipboard_content(
        &self,
    ) -> oneshot::Receiver<anyhow::Result<(Vec<(Vec<u8>, String)>, WidgetFlags)>> {
        self.penholder.fetch_clipboard_content(&engine_view!(self))
    }

    /// Cut clipboard content from the current pen.
    #[allow(clippy::type_complexity)]
    pub fn cut_clipboard_content(
        &mut self,
    ) -> oneshot::Receiver<anyhow::Result<(Vec<(Vec<u8>, String)>, WidgetFlags)>> {
        self.penholder
            .cut_clipboard_content(&mut engine_view_mut!(self))
    }

    /// Bounds of the active pen visual feedback on doc (e.g. selection box, laser, etc.).
    pub fn current_pen_bounds_on_doc(&self) -> Option<p2d::bounding_volume::Aabb> {
        self.penholder.bounds_on_doc(&engine_view!(self))
    }

    pub fn set_doc_layout(&mut self, layout: Layout) -> WidgetFlags {
        if self.document.config.layout != layout {
            self.document.config.layout = layout;
            self.doc_resize_to_fit_content()
        } else {
            self.doc_resize_autoexpand()
        }
    }

    pub fn select_all_strokes(&mut self) -> WidgetFlags {
        let widget_flags = self.change_pen_style(PenStyle::Selector);
        self.store
            .set_selected_keys(&self.store.stroke_keys_as_rendered(), true);
        widget_flags
            | self.current_pen_update_state()
            | self.doc_resize_autoexpand()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport()
    }

    pub fn deselect_all_strokes(&mut self) -> WidgetFlags {
        let widget_flags = self.change_pen_style(PenStyle::Selector);
        self.store
            .set_selected_keys(&self.store.selection_keys_as_rendered(), false);
        widget_flags
            | self.current_pen_update_state()
            | self.doc_resize_autoexpand()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport()
    }

    pub fn select_with_bounds(
        &mut self,
        bounds: Aabb,
        collision: SelectionCollision,
    ) -> WidgetFlags {
        let select = match collision {
            SelectionCollision::Contains => self.store.stroke_keys_as_rendered_in_bounds(bounds),
            SelectionCollision::Intersects => self
                .store
                .stroke_keys_as_rendered_intersecting_bounds(bounds),
        };
        self.store.set_selected_keys(&select, true);
        self.doc_resize_autoexpand()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport()
    }

    pub fn duplicate_selection(&mut self) -> WidgetFlags {
        let new_selected = self.store.duplicate_selection();
        self.store.update_geometry_for_strokes(&new_selected);
        self.current_pen_update_state()
            | self.doc_resize_autoexpand()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport()
    }

    pub fn trash_selection(&mut self) -> WidgetFlags {
        let selection_keys = self.store.selection_keys_as_rendered();
        self.store.set_trashed_keys(&selection_keys, true);
        self.current_pen_update_state()
            | self.doc_resize_autoexpand()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport()
    }

    pub fn nothing_selected(&self) -> bool {
        self.store.selection_keys_unordered().is_empty()
    }

    pub fn change_selection_stroke_colors(&mut self, stroke_color: Color) -> WidgetFlags {
        self.store
            .change_stroke_colors(&self.store.selection_keys_as_rendered(), stroke_color)
            | self.record(Instant::now())
            | self.update_content_rendering_current_viewport()
    }

    pub fn change_selection_fill_colors(&mut self, fill_color: Color) -> WidgetFlags {
        self.store
            .change_fill_colors(&self.store.selection_keys_as_rendered(), fill_color)
            | self.record(Instant::now())
            | self.update_content_rendering_current_viewport()
    }

    pub fn invert_selection_colors(&mut self) -> WidgetFlags {
        self.store
            .invert_color_brightness(&self.store.selection_keys_as_rendered())
            | self.record(Instant::now())
            | self.update_content_rendering_current_viewport()
    }

    pub fn text_selection_change_style<F>(&mut self, modify_func: F) -> WidgetFlags
    where
        F: FnOnce(&mut TextStyle),
    {
        let mut widget_flags = WidgetFlags::default();
        if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
            widget_flags |= typewriter
                .change_text_style_in_modifying_stroke(modify_func, &mut engine_view_mut!(self))
        }
        widget_flags
    }

    pub fn text_selection_remove_attributes(&mut self) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
            widget_flags |=
                typewriter.remove_text_attributes_current_selection(&mut engine_view_mut!(self))
        }
        widget_flags
    }

    pub fn text_select_closest_word(&mut self) {
        if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
            typewriter.select_closest_word(&mut engine_view_mut!(self))
        }
    }

    pub fn text_select_closest_line(&mut self) {
        if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
            typewriter.select_closest_line(&mut engine_view_mut!(self))
        }
    }

    pub fn text_selection_toggle_attribute(
        &mut self,
        text_attribute: TextAttribute,
    ) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
            widget_flags |= typewriter.toggle_text_attribute_current_selection(
                text_attribute,
                &mut engine_view_mut!(self),
            )
        }
        widget_flags
    }

    pub fn text_selection_add_attribute(&mut self, text_attribute: TextAttribute) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
            widget_flags |= typewriter
                .add_text_attribute_current_selection(text_attribute, &mut engine_view_mut!(self))
        }
        widget_flags
    }

    pub fn text_change_color(&mut self, color: Color) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
            if typewriter.selection_range().is_some() {
                widget_flags |= typewriter.replace_text_attribute_current_selection(
                    TextAttribute::TextColor(color),
                    &mut engine_view_mut!(self),
                )
            } else {
                widget_flags |= typewriter.change_text_style_in_modifying_stroke(
                    |style| style.color = color,
                    &mut engine_view_mut!(self),
                )
            }
        }
        widget_flags
    }

    /// Handle a requested animation frame.
    ///
    /// Can request another frame using `EngineViewMut#animation.claim_frame()`.
    pub fn handle_animation_frame(&mut self) {
        self.penholder
            .handle_animation_frame(&mut engine_view_mut!(self));
    }

    pub fn current_pen_style(&self) -> PenStyle {
        self.penholder.current_pen_style(&engine_view!(self))
    }

    pub fn current_pen_style_w_override(&self) -> PenStyle {
        self.penholder
            .current_pen_style_w_override(&engine_view!(self))
    }

    /// Searches document text across TextStrokes, VectorImages, and BitmapImages.
    /// Returns matching snippets and document-space bounding boxes sorted in reading order.
    pub fn search_text(&self, query: &str) -> Vec<crate::textsearch::SearchMatch> {
        let query = query.trim();
        if query.is_empty() {
            return Vec::new();
        }

        let mut matches = Vec::new();
        for key in self.store.stroke_keys_as_rendered() {
            if let Some(stroke) = self.store.get_stroke_ref(key) {
                match stroke {
                    crate::strokes::Stroke::VectorImage(v) => {
                        matches.extend(crate::textsearch::search_image_runs(
                            &v.text_runs,
                            &v.rectangle,
                            query,
                        ));
                    }
                    crate::strokes::Stroke::BitmapImage(b) => {
                        matches.extend(crate::textsearch::search_image_runs(
                            &b.text_runs,
                            &b.rectangle,
                            query,
                        ));
                    }
                    crate::strokes::Stroke::TextStroke(t) => {
                        matches.extend(crate::textsearch::search_text_stroke(t, query));
                    }
                    crate::strokes::Stroke::ShapeStroke(s) => {
                        if let Some(ref label) = s.label
                            && !label.text.trim().is_empty()
                            && label.text.to_lowercase().contains(&query.to_lowercase())
                        {
                            let b = s.bounds();
                            matches.push(crate::textsearch::SearchMatch {
                                bounds: b,
                                text: label.text.clone(),
                                center: b.center(),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }

        // Sort in reading order (top-to-bottom, left-to-right)
        matches.sort_by(|a, b| {
            let y_diff = a.bounds.mins[1] - b.bounds.mins[1];
            if y_diff.abs() > 10.0 {
                a.bounds.mins[1].total_cmp(&b.bounds.mins[1])
            } else {
                a.bounds.mins[0].total_cmp(&b.bounds.mins[0])
            }
        });

        matches
    }

    /// Starts inline centered label editing on the topmost shape containing `pos`.
    pub fn begin_edit_shape_label_at(&mut self, pos: Vector2) -> (bool, WidgetFlags) {
        let mut fallback_key = None;
        let mut preferred_key = None;

        for key in self.store.stroke_keys_as_rendered().into_iter().rev() {
            if self.store.stroke_layer(key)
                == Some(crate::store::chrono_comp::StrokeLayer::Document)
            {
                continue;
            }
            if let Some(crate::strokes::Stroke::ShapeStroke(s)) = self.store.get_stroke_ref(key)
                && s.bounds().contains_local_point(pos)
            {
                if matches!(
                    s.shape,
                    rnote_compose::shapes::Shape::Rectangle(_)
                        | rnote_compose::shapes::Shape::Ellipse(_)
                        | rnote_compose::shapes::Shape::Polygon(_)
                ) {
                    preferred_key = Some(key);
                    break;
                } else if fallback_key.is_none() {
                    fallback_key = Some(key);
                }
            }
        }

        let Some(target_key) = preferred_key.or(fallback_key) else {
            return (false, WidgetFlags::default());
        };

        let mut widget_flags = self.change_pen_style(PenStyle::Selector);
        if let Pen::Selector(selector) = self.penholder.current_pen_mut() {
            widget_flags |= selector.begin_edit_shape_label(target_key, &mut engine_view_mut!(self));
            return (true, widget_flags);
        }
        (false, widget_flags)
    }

    /// Starts inline centered label editing on the most recently created closed shape in Shaper.
    pub fn begin_edit_last_shaper_label(&mut self) -> (bool, WidgetFlags) {
        let last_key = match self.penholder.current_pen_im() {
            Pen::Shaper(shaper) => shaper.last_created_shape_key(),
            _ => None,
        };
        let Some(key) = last_key else {
            return (false, WidgetFlags::default());
        };
        let exists = self.store.get_stroke_ref(key).is_some()
            && !self.store.trashed(key).unwrap_or(true);
        if !exists {
            return (false, WidgetFlags::default());
        }

        let mut widget_flags = self.change_pen_style(PenStyle::Selector);
        if let Pen::Selector(selector) = self.penholder.current_pen_mut() {
            widget_flags |= selector.begin_edit_shape_label(key, &mut engine_view_mut!(self));
            return (true, widget_flags);
        }
        (false, widget_flags)
    }

    /// Extracts text contained within the given bounding box (or current selection if None) in natural reading order.
    pub fn extract_text(&self, bounds: Option<Aabb>) -> Option<String> {
        let b = bounds.or_else(|| {
            let selection = self.store.selection_keys_as_rendered();
            self.store.bounds_for_strokes(&selection)
        })?;
        let words = self.store.extract_text_in_bounds(b);
        if words.is_empty() {
            None
        } else {
            Some(words.join(" "))
        }
    }

    /// Exports selected `TextStroke`s (or active Typewriter stroke) back into Markdown format.
    /// Falls back to `extract_text(bounds)` when no `TextStroke` is selected.
    pub fn extract_markdown(&self, bounds: Option<Aabb>) -> Option<String> {
        let mut md_blocks: Vec<String> = Vec::new();
        for key in self.store.selection_keys_as_rendered() {
            if let Some(crate::strokes::Stroke::TextStroke(ts)) = self.store.get_stroke_ref(key) {
                let md = crate::strokes::markdown::textstroke_to_markdown(ts);
                if !md.trim().is_empty() {
                    md_blocks.push(md);
                }
            }
        }
        if md_blocks.is_empty() {
            if let Some(key) = self.penholder.active_typewriter_stroke_key() {
                if let Some(crate::strokes::Stroke::TextStroke(ts)) = self.store.get_stroke_ref(key) {
                    let md = crate::strokes::markdown::textstroke_to_markdown(ts);
                    if !md.trim().is_empty() {
                        md_blocks.push(md);
                    }
                }
            }
        }
        if !md_blocks.is_empty() {
            return Some(md_blocks.join("\n\n"));
        }
        self.extract_text(bounds)
    }
}

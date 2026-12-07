// Imports
use super::{ModifyState, ResizeCorner, Selector, SelectorState};
use crate::WidgetFlags;
use crate::engine::EngineViewMut;
use crate::pens::PenBehaviour;
use crate::pens::pensconfig::selectorconfig::SelectorStyle;
use crate::snap::SnapCorner;
use crate::store::StrokeKey;
use p2d::bounding_volume::{Aabb, BoundingVolume};
use p2d::math::Vector2;
use p2d::query::PointQuery;
use rnote_compose::eventresult::{EventPropagation, EventResult};
use rnote_compose::ext::{AabbExt, Vector2Ext};
use rnote_compose::penevent::{KeyboardKey, ModifierKey, PenProgress};
use rnote_compose::penpath::Element;
use rnote_compose::shapes::Shapeable;
use std::collections::HashSet;
use std::time::Instant;

use unicode_segmentation::UnicodeSegmentation;

impl Selector {
    fn regen_shape_label_stroke(stroke_key: StrokeKey, engine_view: &mut EngineViewMut) {
        engine_view.store.update_geometry_for_stroke(stroke_key);
        engine_view.store.regenerate_rendering_for_stroke_threaded(
            engine_view.tasks_tx.clone(),
            stroke_key,
            engine_view.camera.viewport(),
            engine_view.camera.image_scale(),
        );
    }

    pub(super) fn finish_edit_shape_label(
        &mut self,
        stroke_key: StrokeKey,
        now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> WidgetFlags {
        if let Some(crate::strokes::Stroke::ShapeStroke(shapestroke)) =
            engine_view.store.get_stroke_mut(stroke_key)
            && shapestroke
                .label
                .as_ref()
                .is_some_and(|l| l.text.is_empty())
        {
            shapestroke.label = None;
        }
        Self::regen_shape_label_stroke(stroke_key, engine_view);
        let mut wf = engine_view.store.record(now);
        self.state = SelectorState::Idle;
        wf.enable_text_input = Some(false);
        wf.store_modified = true;
        wf.redraw = true;
        wf
    }

    pub(super) fn handle_pen_event_down(
        &mut self,
        element: Element,
        modifier_keys: HashSet<ModifierKey>,
        now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();
        self.pos = Some(element.pos);

        let mut finish_edit_key: Option<StrokeKey> = None;
        let event_result = match &mut self.state {
            SelectorState::EditShapeLabel { stroke_key } => {
                let key = *stroke_key;
                let inside = engine_view
                    .store
                    .get_stroke_ref(key)
                    .is_some_and(|s| s.bounds().contains_local_point(element.pos));
                if inside {
                    EventResult {
                        handled: true,
                        propagate: EventPropagation::Stop,
                        progress: PenProgress::InProgress,
                    }
                } else {
                    finish_edit_key = Some(key);
                    EventResult {
                        handled: true,
                        propagate: EventPropagation::Stop,
                        progress: PenProgress::Finished,
                    }
                }
            }
            SelectorState::Idle
            | SelectorState::TextSelected { .. }
            | SelectorState::AreaSelected { .. } => {
                // Deselect on start
                let selection_keys = engine_view.store.selection_keys_as_rendered();
                if !selection_keys.is_empty() {
                    engine_view.store.set_selected_keys(&selection_keys, false);
                    widget_flags.store_modified = true;
                }

                self.state = SelectorState::Selecting {
                    path: vec![element],
                };

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::InProgress,
                }
            }
            SelectorState::Selecting { path } => {
                Self::add_to_select_path(
                    engine_view.config.pens_config.selector_config.style,
                    path,
                    element,
                );
                // possibly nudge camera
                widget_flags |= engine_view
                    .camera
                    .nudge_w_pos(element.pos, engine_view.document);
                widget_flags |= engine_view
                    .document
                    .expand_autoexpand(engine_view.camera, engine_view.store);
                engine_view.store.regenerate_rendering_in_viewport_threaded(
                    engine_view.tasks_tx.clone(),
                    false,
                    engine_view.camera.viewport(),
                    engine_view.camera.image_scale(),
                );

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::InProgress,
                }
            }
            SelectorState::ModifySelection {
                modify_state,
                selection,
                selection_bounds,
            } => {
                let mut progress = PenProgress::InProgress;

                match modify_state {
                    ModifyState::Idle => {
                        // If we click on another, not-already selected stroke while in separate style or
                        // while pressing Shift, we add it to the selection
                        let key_to_add = engine_view
                            .store
                            .stroke_hitboxes_contain_coord(
                                engine_view.camera.viewport(),
                                element.pos,
                            )
                            .into_iter()
                            .filter(|&k| engine_view.store.stroke_layer(k) != Some(crate::store::chrono_comp::StrokeLayer::Document))
                            .last();

                        if (modifier_keys.contains(&ModifierKey::KeyboardShift))
                            && key_to_add
                                .and_then(|key| engine_view.store.selected(key).map(|s| !s))
                                .unwrap_or(false)
                        {
                            let key_to_add = key_to_add.unwrap();
                            engine_view.store.set_selected(key_to_add, true);
                            selection.push(key_to_add);
                            if let Some(new_bounds) =
                                engine_view.store.bounds_for_strokes(selection)
                            {
                                *selection_bounds = new_bounds;
                            }
                        } else if let Some((stroke_key, vertex_index)) =
                            Self::single_selected_shape(selection, engine_view.store).and_then(
                                |(key, shapestroke)| {
                                    crate::pens::shaperecognizer::shape_control_vertices(
                                        &shapestroke.shape,
                                    )
                                    .into_iter()
                                    .enumerate()
                                    .find(|(_, v)| {
                                        Self::vertex_node_sphere(*v, engine_view.camera)
                                            .contains_local_point(element.pos)
                                    })
                                    .map(|(idx, _)| (key, idx))
                                },
                            )
                        {
                            *modify_state = ModifyState::EditVertex {
                                stroke_key,
                                vertex_index,
                            };
                        } else if Self::rotate_node_sphere(*selection_bounds, engine_view.camera)
                            .contains_local_point(element.pos)
                        {
                            // clicking on the rotate node
                            let rotation_angle = {
                                let vec = element.pos - selection_bounds.center();
                                Vector2::X.angle_to(vec)
                            };

                            *modify_state = ModifyState::Rotate {
                                rotation_center: selection_bounds.center(),
                                start_rotation_angle: rotation_angle,
                                current_rotation_angle: rotation_angle,
                            };
                            // clicking on one of the resize nodes at the corners
                        } else if Self::resize_node_bounds(
                            ResizeCorner::TopLeft,
                            *selection_bounds,
                            engine_view.camera,
                        )
                        .contains_local_point(element.pos)
                        {
                            *modify_state = ModifyState::Resize {
                                from_corner: ResizeCorner::TopLeft,
                                start_bounds: *selection_bounds,
                                start_pos: element.pos,
                                last_rendered_bounds: *selection_bounds,
                            }
                        } else if Self::resize_node_bounds(
                            ResizeCorner::TopRight,
                            *selection_bounds,
                            engine_view.camera,
                        )
                        .contains_local_point(element.pos)
                        {
                            *modify_state = ModifyState::Resize {
                                from_corner: ResizeCorner::TopRight,
                                start_bounds: *selection_bounds,
                                start_pos: element.pos,
                                last_rendered_bounds: *selection_bounds,
                            }
                        } else if Self::resize_node_bounds(
                            ResizeCorner::BottomLeft,
                            *selection_bounds,
                            engine_view.camera,
                        )
                        .contains_local_point(element.pos)
                        {
                            *modify_state = ModifyState::Resize {
                                from_corner: ResizeCorner::BottomLeft,
                                start_bounds: *selection_bounds,
                                start_pos: element.pos,
                                last_rendered_bounds: *selection_bounds,
                            }
                        } else if Self::resize_node_bounds(
                            ResizeCorner::BottomRight,
                            *selection_bounds,
                            engine_view.camera,
                        )
                        .contains_local_point(element.pos)
                        {
                            *modify_state = ModifyState::Resize {
                                from_corner: ResizeCorner::BottomRight,
                                start_bounds: *selection_bounds,
                                start_pos: element.pos,
                                last_rendered_bounds: *selection_bounds,
                            }
                        } else if engine_view.config.pens_config.selector_config.style
                            == SelectorStyle::Single
                            && key_to_add
                                .and_then(|key| engine_view.store.selected(key).map(|s| !s))
                                .unwrap_or(false)
                        {
                            // defer the [SelectorStyle::Single] after checking whether we are
                            // clicking on a selection node
                            let key_to_add = key_to_add.unwrap();
                            engine_view.store.set_selected(key_to_add, true);
                            selection.push(key_to_add);
                            if let Some(new_bounds) =
                                engine_view.store.bounds_for_strokes(selection)
                            {
                                *selection_bounds = new_bounds;
                            }
                        } else if selection_bounds.contains_local_point(element.pos) {
                            let snap_corner =
                                SnapCorner::determine_from_bounds(*selection_bounds, element.pos);

                            // clicking inside the selection bounds, triggering translation
                            *modify_state = ModifyState::Translate {
                                start_pos: element.pos,
                                current_pos: element.pos,
                                snap_corner,
                            };
                        } else {
                            // when clicking outside the selection bounds, reset
                            engine_view.store.set_selected_keys(selection, false);
                            self.state = SelectorState::Idle;

                            progress = PenProgress::Finished;
                        }
                    }
                    ModifyState::Translate {
                        start_pos: _,
                        current_pos,
                        snap_corner,
                    } => {
                        let snap_corner_pos = match snap_corner {
                            SnapCorner::TopLeft => selection_bounds.mins,
                            SnapCorner::TopRight => {
                                Vector2::new(selection_bounds.maxs[0], selection_bounds.mins[1])
                            }
                            SnapCorner::BottomLeft => {
                                Vector2::new(selection_bounds.mins[0], selection_bounds.maxs[1])
                            }
                            SnapCorner::BottomRight => selection_bounds.maxs,
                        };

                        let offset = engine_view.document.snap_position(
                            snap_corner_pos + (element.pos - *current_pos),
                            engine_view.config,
                        ) - snap_corner_pos;

                        if offset.length()
                            > Self::TRANSLATE_OFFSET_THRESHOLD / engine_view.camera.total_zoom()
                        {
                            // move selection
                            engine_view.store.translate_strokes(selection, offset);
                            engine_view
                                .store
                                .translate_strokes_images(selection, offset);
                            *selection_bounds = selection_bounds.translate(offset);
                            *current_pos += offset;
                        }

                        // possibly nudge camera
                        widget_flags |= engine_view
                            .camera
                            .nudge_w_pos(element.pos, engine_view.document);
                        widget_flags |= engine_view
                            .document
                            .expand_autoexpand(engine_view.camera, engine_view.store);
                        engine_view.store.regenerate_rendering_in_viewport_threaded(
                            engine_view.tasks_tx.clone(),
                            false,
                            engine_view.camera.viewport(),
                            engine_view.camera.image_scale(),
                        );
                    }
                    ModifyState::Rotate {
                        rotation_center,
                        start_rotation_angle: _,
                        current_rotation_angle,
                    } => {
                        let new_rotation_angle = {
                            let vec = element.pos - *rotation_center;
                            Vector2::X.angle_to(vec)
                        };
                        let angle_delta = new_rotation_angle - *current_rotation_angle;

                        if angle_delta.abs() > Self::ROTATE_ANGLE_THRESHOLD {
                            engine_view.store.rotate_strokes(
                                selection,
                                angle_delta,
                                *rotation_center,
                            );
                            engine_view.store.rotate_strokes_images(
                                selection,
                                angle_delta,
                                *rotation_center,
                            );

                            if let Some(new_bounds) =
                                engine_view.store.bounds_for_strokes(selection)
                            {
                                *selection_bounds = new_bounds;
                            }
                            *current_rotation_angle = new_rotation_angle;
                        }
                    }
                    ModifyState::Resize {
                        from_corner,
                        start_bounds,
                        start_pos,
                        last_rendered_bounds,
                    } => {
                        let lock_aspectratio = engine_view
                            .config
                            .pens_config
                            .selector_config
                            .resize_lock_aspectratio
                            || modifier_keys.contains(&ModifierKey::KeyboardCtrl);
                        let snap_corner_pos = match from_corner {
                            ResizeCorner::TopLeft => start_bounds.mins,
                            ResizeCorner::TopRight => {
                                Vector2::new(start_bounds.maxs[0], start_bounds.mins[1])
                            }
                            ResizeCorner::BottomLeft => {
                                Vector2::new(start_bounds.mins[0], start_bounds.maxs[1])
                            }
                            ResizeCorner::BottomRight => start_bounds.maxs,
                        };
                        let pivot = match from_corner {
                            ResizeCorner::TopLeft => start_bounds.maxs,
                            ResizeCorner::TopRight => {
                                Vector2::new(start_bounds.mins[0], start_bounds.maxs[1])
                            }
                            ResizeCorner::BottomLeft => {
                                Vector2::new(start_bounds.maxs[0], start_bounds.mins[1])
                            }
                            ResizeCorner::BottomRight => start_bounds.mins,
                        };
                        let mut offset_to_start = element.pos - *start_pos;
                        if !lock_aspectratio {
                            offset_to_start = engine_view.document.snap_position(
                                snap_corner_pos + offset_to_start,
                                engine_view.config,
                            ) - snap_corner_pos;
                        }
                        offset_to_start = match from_corner {
                            ResizeCorner::TopLeft => -offset_to_start,
                            ResizeCorner::TopRight => {
                                Vector2::new(offset_to_start[0], -offset_to_start[1])
                            }
                            ResizeCorner::BottomLeft => {
                                Vector2::new(-offset_to_start[0], offset_to_start[1])
                            }
                            ResizeCorner::BottomRight => offset_to_start,
                        };
                        if lock_aspectratio {
                            let start_extents = start_bounds.extents();
                            let start_mean = start_extents.mean();
                            let offset_mean = offset_to_start.mean();
                            offset_to_start = start_extents * (offset_mean / start_mean);
                        }
                        let min_extents = Vector2::splat(2.) / engine_view.camera.total_zoom();
                        let scale = (start_bounds.extents() + offset_to_start).maxs(&min_extents)
                            / selection_bounds.extents();

                        // resize strokes
                        engine_view
                            .store
                            .scale_strokes_with_pivot(selection, scale, pivot);
                        engine_view
                            .store
                            .scale_strokes_images_with_pivot(selection, scale, pivot);
                        *selection_bounds = selection_bounds
                            .translate(-pivot)
                            .scale_non_uniform(scale)
                            .translate(pivot);

                        // possibly nudge camera
                        widget_flags |= engine_view
                            .camera
                            .nudge_w_pos(element.pos, engine_view.document);
                        widget_flags |= engine_view
                            .document
                            .expand_autoexpand(engine_view.camera, engine_view.store);

                        // Rerender but based on some conditions
                        const RERENDER_BOUNDS_FACTOR: f64 = 1.5;
                        let last_rendered_bounds_scale =
                            selection_bounds.extents() / last_rendered_bounds.extents();

                        if last_rendered_bounds_scale[0] < 1. / RERENDER_BOUNDS_FACTOR
                            || last_rendered_bounds_scale[0] > RERENDER_BOUNDS_FACTOR
                            || last_rendered_bounds_scale[1] < 1. / RERENDER_BOUNDS_FACTOR
                            || last_rendered_bounds_scale[1] > RERENDER_BOUNDS_FACTOR
                        {
                            let selection_in_viewport: Vec<StrokeKey> = engine_view
                                .store
                                .filter_keys_intersecting_bounds::<&Vec<StrokeKey>>(
                                    selection,
                                    engine_view.camera.viewport(),
                                )
                                .copied()
                                .collect();
                            engine_view.store.regenerate_rendering_for_strokes(
                                &selection_in_viewport,
                                engine_view.camera.viewport(),
                                engine_view.camera.image_scale(),
                            );
                            *last_rendered_bounds = *selection_bounds;
                        }
                    }
                    ModifyState::EditVertex {
                        stroke_key,
                        vertex_index,
                    } => {
                        let target_pos = engine_view
                            .document
                            .snap_position(element.pos, engine_view.config);
                        let constrain = modifier_keys.contains(&ModifierKey::KeyboardShift);

                        if let Some(crate::strokes::Stroke::ShapeStroke(shapestroke)) =
                            engine_view.store.get_stroke_mut(*stroke_key)
                        {
                            crate::pens::shaperecognizer::set_shape_control_vertex(
                                &mut shapestroke.shape,
                                *vertex_index,
                                target_pos,
                                constrain,
                            );
                        }

                        engine_view.store.update_geometry_for_stroke(*stroke_key);
                        engine_view.store.regenerate_rendering_for_stroke_threaded(
                            engine_view.tasks_tx.clone(),
                            *stroke_key,
                            engine_view.camera.viewport(),
                            engine_view.camera.image_scale(),
                        );

                        if let Some(new_bounds) = engine_view.store.bounds_for_strokes(selection) {
                            *selection_bounds = new_bounds;
                        }
                        widget_flags.redraw = true;
                    }
                }

                widget_flags.store_modified = true;

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress,
                }
            }
        };

        if let Some(key) = finish_edit_key {
            widget_flags |= self.finish_edit_shape_label(key, now, engine_view);
        }

        (event_result, widget_flags)
    }

    pub(super) fn handle_pen_event_up(
        &mut self,
        element: Element,
        _modifier_keys: HashSet<ModifierKey>,
        _now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();
        self.pos = Some(element.pos);

        let event_result = match &mut self.state {
            SelectorState::Idle
            | SelectorState::TextSelected { .. }
            | SelectorState::AreaSelected { .. } => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::Idle,
            },
            SelectorState::EditShapeLabel { .. } => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::InProgress,
            },
            SelectorState::Selecting { path } => {
                let mut progress = PenProgress::Finished;
                Self::add_to_select_path(
                    engine_view.config.pens_config.selector_config.style,
                    path,
                    element,
                );

                if engine_view.config.pens_config.selector_config.style == SelectorStyle::Text {
                    if let (Some(first), Some(last)) = (path.first(), path.last()) {
                        let aabb = Aabb::new_positive(first.pos, last.pos);
                        if aabb.extents()[0] < 4.0 && aabb.extents()[1] < 4.0 {
                            self.state = SelectorState::Idle;
                        } else {
                            let runs = engine_view.store.extract_text_runs_in_bounds(aabb);
                            if !runs.is_empty() {
                                let text = runs
                                    .iter()
                                    .map(|(w, _)| w.as_str())
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                let raw_boxes: Vec<Aabb> =
                                    runs.into_iter().map(|(_, b)| b).collect();
                                let word_boxes =
                                    crate::store::StrokeStore::merge_word_boxes_into_line_spans(
                                        raw_boxes,
                                    );
                                let preview: String = text.chars().take(35).collect();

                                let mut combined_bounds = aabb;
                                for b in &word_boxes {
                                    combined_bounds.merge(b);
                                }

                                self.state = SelectorState::TextSelected {
                                    bounds: combined_bounds,
                                    word_boxes,
                                    text: text.clone(),
                                };
                                widget_flags.clipboard_content = Some(vec![
                                    (text.into_bytes(), "text/plain".to_string()),
                                ]);
                                widget_flags.clipboard_toast =
                                    Some(format!("Text copied: \"{preview}...\""));
                                progress = PenProgress::Finished;
                            } else if cfg!(target_os = "macos")
                                && aabb.extents()[0] >= 12.0
                                && aabb.extents()[1] >= 12.0
                            {
                                // Automatic OCR fallback when dragging Text Selector over scanned PDFs, images, or handwriting on macOS
                                if let Some(png_bytes) =
                                    engine_view.store.generate_area_ocr_png_bytes(
                                        engine_view.document.config.background,
                                        aabb,
                                    )
                                {
                                    self.state = SelectorState::TextSelected {
                                        bounds: aabb,
                                        word_boxes: vec![aabb],
                                        text: String::new(),
                                    };
                                    widget_flags.clipboard_content = Some(vec![(
                                        png_bytes,
                                        String::from("image/x-rnote-ocr-fallback"),
                                    )]);
                                } else {
                                    self.state = SelectorState::Idle;
                                    widget_flags.clipboard_toast =
                                        Some(String::from("No text found in selection"));
                                }
                                progress = PenProgress::Finished;
                            } else {
                                self.state = SelectorState::Idle;
                                widget_flags.clipboard_toast =
                                    Some(String::from("No text found in selection"));
                                progress = PenProgress::Finished;
                            }
                        }
                    } else {
                        self.state = SelectorState::Idle;
                    }
                    widget_flags |= self.update_state(engine_view);

                    return (
                        EventResult {
                            handled: true,
                            propagate: EventPropagation::Stop,
                            progress,
                        },
                        widget_flags,
                    );
                }

                let new_selection = match engine_view.config.pens_config.selector_config.style {
                    SelectorStyle::Text => vec![],
                    SelectorStyle::Polygon => {
                        if path.len() >= 3 {
                            engine_view
                                .store
                                .strokes_hitboxes_contained_in_path_polygon(
                                    path,
                                    engine_view.camera.viewport(),
                                )
                                .into_iter()
                                .filter(|&k| engine_view.store.stroke_layer(k) != Some(crate::store::chrono_comp::StrokeLayer::Document))
                                .collect()
                        } else {
                            vec![]
                        }
                    }
                    SelectorStyle::Rectangle => {
                        if let Some(first) = path.first()
                            && let Some(last) = path.last()
                        {
                            let aabb = Aabb::new_positive(first.pos, last.pos);
                            engine_view
                                .store
                                .strokes_hitboxes_contained_in_aabb(
                                    aabb,
                                    engine_view.camera.viewport(),
                                )
                                .into_iter()
                                .filter(|&k| engine_view.store.stroke_layer(k) != Some(crate::store::chrono_comp::StrokeLayer::Document))
                                .collect()
                        } else {
                            vec![]
                        }
                    }
                    SelectorStyle::Single => {
                        if let Some(key) = path.last().and_then(|last| {
                            engine_view
                                .store
                                .stroke_hitboxes_contain_coord(
                                    engine_view.camera.viewport(),
                                    last.pos,
                                )
                                .into_iter()
                                .filter(|&k| engine_view.store.stroke_layer(k) != Some(crate::store::chrono_comp::StrokeLayer::Document))
                                .last()
                        }) {
                            vec![key]
                        } else {
                            vec![]
                        }
                    }
                    SelectorStyle::IntersectingPath => {
                        if path.len() >= 3 {
                            engine_view
                                .store
                                .strokes_hitboxes_intersect_path(
                                    path,
                                    engine_view.camera.viewport(),
                                )
                                .into_iter()
                                .filter(|&k| engine_view.store.stroke_layer(k) != Some(crate::store::chrono_comp::StrokeLayer::Document))
                                .collect()
                        } else {
                            vec![]
                        }
                    }
                };

                if !new_selection.is_empty() {
                    engine_view.store.set_selected_keys(&new_selection, true);

                    widget_flags.store_modified = true;
                    widget_flags.deselect_color_setters = true;

                    progress = PenProgress::InProgress;
                    widget_flags |= self.update_state(engine_view);
                } else {
                    let area_bounds = match engine_view.config.pens_config.selector_config.style {
                        SelectorStyle::Rectangle => {
                            if let (Some(first), Some(last)) = (path.first(), path.last()) {
                                Some(Aabb::new_positive(first.pos, last.pos))
                            } else {
                                None
                            }
                        }
                        SelectorStyle::Polygon => {
                            if path.len() >= 3 {
                                let mut b = Aabb::new_invalid();
                                for p in path {
                                    b.take_point(p.pos);
                                }
                                if b.assert_valid().is_ok() {
                                    Some(b)
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };

                    if let Some(bounds) = area_bounds
                        && bounds.extents()[0] >= 5.0
                        && bounds.extents()[1] >= 5.0
                    {
                        let scale = engine_view.camera.scale_factor();
                        if let Some((_, flags)) = engine_view.store.generate_area_snippet_clipboard(
                            engine_view.document.config.background,
                            bounds,
                            Some(scale),
                            true,
                        ) {
                            widget_flags |= flags;
                            self.state = SelectorState::AreaSelected { bounds };
                        } else {
                            self.state = SelectorState::Idle;
                        }
                    } else {
                        self.state = SelectorState::Idle;
                    }
                    widget_flags.redraw = true;
                }

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress,
                }
            }
            SelectorState::ModifySelection {
                modify_state,
                selection,
                selection_bounds,
            } => {
                match modify_state {
                    ModifyState::Translate { .. }
                    | ModifyState::Rotate { .. }
                    | ModifyState::Resize { .. }
                    | ModifyState::EditVertex { .. } => {
                        engine_view.store.update_geometry_for_strokes(selection);
                        widget_flags |= engine_view
                            .document
                            .resize_autoexpand(engine_view.store, engine_view.camera);
                        engine_view.store.regenerate_rendering_in_viewport_threaded(
                            engine_view.tasks_tx.clone(),
                            false,
                            engine_view.camera.viewport(),
                            engine_view.camera.image_scale(),
                        );

                        if let Some(new_bounds) = engine_view.store.bounds_for_strokes(selection) {
                            *selection_bounds = new_bounds;
                        }
                        // We would need to update bounds held in the modify state, but since we transition into either
                        // the up or hover state anyway that is not actually needed.

                        widget_flags |= engine_view.store.record(Instant::now());
                        widget_flags.store_modified = true;
                    }
                    _ => {}
                }

                *modify_state = ModifyState::Idle;

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Proceed,
                    progress: PenProgress::InProgress,
                }
            }
        };

        (event_result, widget_flags)
    }

    pub(super) fn handle_pen_event_proximity(
        &mut self,
        element: Element,
        _modifier_keys: HashSet<ModifierKey>,
        _now: Instant,
        _engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let widget_flags = WidgetFlags::default();
        self.pos = Some(element.pos);

        let event_result = match &mut self.state {
            SelectorState::Idle
            | SelectorState::TextSelected { .. }
            | SelectorState::AreaSelected { .. } => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::Idle,
            },
            SelectorState::EditShapeLabel { .. } => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::InProgress,
            },
            SelectorState::Selecting { .. } => EventResult {
                handled: true,
                propagate: EventPropagation::Stop,
                progress: PenProgress::InProgress,
            },
            SelectorState::ModifySelection { modify_state, .. } => {
                *modify_state = ModifyState::Idle;

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::InProgress,
                }
            }
        };

        (event_result, widget_flags)
    }

    pub(super) fn handle_pen_event_keypressed(
        &mut self,
        keyboard_key: KeyboardKey,
        modifier_keys: HashSet<ModifierKey>,
        now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();
        self.pos = None;

        let mut enter_edit_shape: Option<StrokeKey> = None;
        let mut finish_edit_shape: Option<StrokeKey> = None;

        let event_result = match &mut self.state {
            SelectorState::EditShapeLabel { stroke_key } => {
                let key = *stroke_key;
                match keyboard_key {
                    KeyboardKey::BackSpace => {
                        if let Some(crate::strokes::Stroke::ShapeStroke(shapestroke)) =
                            engine_view.store.get_stroke_mut(key)
                            && let Some(ref mut label) = shapestroke.label
                            && let Some((last_idx, _)) =
                                label.text.grapheme_indices(true).next_back()
                        {
                            label.text.truncate(last_idx);
                        }
                        Self::regen_shape_label_stroke(key, engine_view);
                        widget_flags.store_modified = true;
                        widget_flags.redraw = true;
                        EventResult {
                            handled: true,
                            propagate: EventPropagation::Stop,
                            progress: PenProgress::InProgress,
                        }
                    }
                    KeyboardKey::CarriageReturn | KeyboardKey::Linefeed => {
                        if modifier_keys.contains(&ModifierKey::KeyboardShift) {
                            if let Some(crate::strokes::Stroke::ShapeStroke(shapestroke)) =
                                engine_view.store.get_stroke_mut(key)
                            {
                                let label = shapestroke.label.get_or_insert_with(|| {
                                    crate::strokes::ShapeStroke::default_label_for_style(
                                        &shapestroke.style,
                                    )
                                });
                                label.text.push('\n');
                            }
                            Self::regen_shape_label_stroke(key, engine_view);
                            widget_flags.store_modified = true;
                            widget_flags.redraw = true;
                            EventResult {
                                handled: true,
                                propagate: EventPropagation::Stop,
                                progress: PenProgress::InProgress,
                            }
                        } else {
                            finish_edit_shape = Some(key);
                            EventResult {
                                handled: true,
                                propagate: EventPropagation::Stop,
                                progress: PenProgress::Finished,
                            }
                        }
                    }
                    KeyboardKey::Escape => {
                        finish_edit_shape = Some(key);
                        EventResult {
                            handled: true,
                            propagate: EventPropagation::Stop,
                            progress: PenProgress::Finished,
                        }
                    }
                    _ => EventResult {
                        handled: false,
                        propagate: EventPropagation::Proceed,
                        progress: PenProgress::InProgress,
                    },
                }
            }
            SelectorState::Idle => match keyboard_key {
                KeyboardKey::Unicode('a') => {
                    if modifier_keys.contains(&ModifierKey::KeyboardCtrl) {
                        self.select_all(engine_view, &mut widget_flags);

                        EventResult {
                            handled: true,
                            propagate: EventPropagation::Stop,
                            progress: PenProgress::InProgress,
                        }
                    } else {
                        EventResult {
                            handled: false,
                            propagate: EventPropagation::Proceed,
                            progress: PenProgress::InProgress,
                        }
                    }
                }
                _ => EventResult {
                    handled: false,
                    propagate: EventPropagation::Proceed,
                    progress: PenProgress::InProgress,
                },
            },
            SelectorState::TextSelected { .. } | SelectorState::AreaSelected { .. } => match keyboard_key {
                KeyboardKey::Escape => {
                    self.state = SelectorState::Idle;
                    widget_flags.redraw = true;
                    EventResult {
                        handled: true,
                        propagate: EventPropagation::Stop,
                        progress: PenProgress::Finished,
                    }
                }
                _ => EventResult {
                    handled: false,
                    propagate: EventPropagation::Proceed,
                    progress: PenProgress::InProgress,
                },
            },
            SelectorState::Selecting { .. } => match keyboard_key {
                KeyboardKey::Unicode('a') => {
                    if modifier_keys.contains(&ModifierKey::KeyboardCtrl) {
                        self.select_all(engine_view, &mut widget_flags);

                        EventResult {
                            handled: true,
                            propagate: EventPropagation::Stop,
                            progress: PenProgress::InProgress,
                        }
                    } else {
                        EventResult {
                            handled: false,
                            propagate: EventPropagation::Proceed,
                            progress: PenProgress::InProgress,
                        }
                    }
                }
                _ => EventResult {
                    handled: false,
                    propagate: EventPropagation::Proceed,
                    progress: PenProgress::InProgress,
                },
            },
            SelectorState::ModifySelection { selection, .. } => {
                match keyboard_key {
                    KeyboardKey::Unicode('a') => {
                        if modifier_keys.contains(&ModifierKey::KeyboardCtrl) {
                            self.select_all(engine_view, &mut widget_flags);

                            EventResult {
                                handled: true,
                                propagate: EventPropagation::Stop,
                                progress: PenProgress::InProgress,
                            }
                        } else {
                            EventResult {
                                handled: false,
                                propagate: EventPropagation::Proceed,
                                progress: PenProgress::InProgress,
                            }
                        }
                    }
                    KeyboardKey::Unicode('d') => {
                        //Duplicate selection
                        if modifier_keys.contains(&ModifierKey::KeyboardCtrl) {
                            let duplicated = engine_view.store.duplicate_selection();
                            engine_view.store.update_geometry_for_strokes(&duplicated);
                            engine_view.store.regenerate_rendering_for_strokes_threaded(
                                engine_view.tasks_tx.clone(),
                                &duplicated,
                                engine_view.camera.viewport(),
                                engine_view.camera.image_scale(),
                            );

                            widget_flags |= engine_view.store.record(Instant::now());
                            widget_flags.resize = true;
                            widget_flags.store_modified = true;

                            widget_flags |= self.update_state(engine_view);

                            EventResult {
                                handled: true,
                                propagate: EventPropagation::Stop,
                                progress: PenProgress::InProgress,
                            }
                        } else {
                            EventResult {
                                handled: false,
                                propagate: EventPropagation::Proceed,
                                progress: PenProgress::InProgress,
                            }
                        }
                    }
                    KeyboardKey::Delete | KeyboardKey::BackSpace => {
                        engine_view.store.set_trashed_keys(selection, true);
                        widget_flags |= super::cancel_selection(selection, engine_view);
                        self.state = SelectorState::Idle;
                        EventResult {
                            handled: true,
                            propagate: EventPropagation::Stop,
                            progress: PenProgress::Finished,
                        }
                    }
                    KeyboardKey::Escape => {
                        widget_flags |= super::cancel_selection(selection, engine_view);
                        self.state = SelectorState::Idle;
                        EventResult {
                            handled: true,
                            propagate: EventPropagation::Stop,
                            progress: PenProgress::Finished,
                        }
                    }
                    KeyboardKey::CarriageReturn | KeyboardKey::Linefeed => {
                        if let Some((key, _)) =
                            Self::single_selected_shape(selection, engine_view.store)
                        {
                            enter_edit_shape = Some(key);
                            EventResult {
                                handled: true,
                                propagate: EventPropagation::Stop,
                                progress: PenProgress::InProgress,
                            }
                        } else {
                            EventResult {
                                handled: false,
                                propagate: EventPropagation::Proceed,
                                progress: PenProgress::InProgress,
                            }
                        }
                    }
                    _ => EventResult {
                        handled: false,
                        propagate: EventPropagation::Proceed,
                        progress: PenProgress::InProgress,
                    },
                }
            }
        };

        if let Some(key) = enter_edit_shape {
            widget_flags |= self.begin_edit_shape_label(key, engine_view);
        }
        if let Some(key) = finish_edit_shape {
            widget_flags |= self.finish_edit_shape_label(key, now, engine_view);
        }

        (event_result, widget_flags)
    }

    pub(super) fn handle_pen_event_text(
        &mut self,
        text: String,
        _now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();
        self.pos = None;

        let event_result = match &mut self.state {
            SelectorState::EditShapeLabel { stroke_key } => {
                let key = *stroke_key;
                if let Some(crate::strokes::Stroke::ShapeStroke(shapestroke)) =
                    engine_view.store.get_stroke_mut(key)
                {
                    let label = shapestroke.label.get_or_insert_with(|| {
                        crate::strokes::ShapeStroke::default_label_for_style(&shapestroke.style)
                    });
                    label.text.push_str(&text);
                }
                Self::regen_shape_label_stroke(key, engine_view);
                widget_flags.store_modified = true;
                widget_flags.redraw = true;
                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::InProgress,
                }
            }
            SelectorState::Idle
            | SelectorState::TextSelected { .. }
            | SelectorState::AreaSelected { .. } => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::Idle,
            },
            SelectorState::Selecting { .. } => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::InProgress,
            },
            SelectorState::ModifySelection { .. } => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::InProgress,
            },
        };

        (event_result, widget_flags)
    }

    pub(super) fn handle_pen_event_cancel(
        &mut self,
        now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();
        self.pos = None;

        let mut finish_edit_shape: Option<StrokeKey> = None;
        let event_result = match &mut self.state {
            SelectorState::EditShapeLabel { stroke_key } => {
                finish_edit_shape = Some(*stroke_key);
                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::Finished,
                }
            }
            SelectorState::Idle
            | SelectorState::TextSelected { .. }
            | SelectorState::AreaSelected { .. } => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::Idle,
            },
            SelectorState::Selecting { .. } => {
                self.state = SelectorState::Idle;
                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::Finished,
                }
            }
            SelectorState::ModifySelection { selection, .. } => {
                widget_flags |= super::cancel_selection(selection, engine_view);
                self.state = SelectorState::Idle;
                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::Finished,
                }
            }
        };

        if let Some(key) = finish_edit_shape {
            widget_flags |= self.finish_edit_shape_label(key, now, engine_view);
        }

        (event_result, widget_flags)
    }
}

// Imports
use super::buildable::{Buildable, BuilderCreator, BuilderProgress};
use crate::eventresult::EventPropagation;
use crate::penevent::{PenEvent, PenState};
use crate::penpath::Element;
use crate::shapes::Polygon;
use crate::style::{Composer, indicators};
use crate::{Constraints, EventResult};
use crate::{Shape, Style};
use p2d::bounding_volume::{Aabb, BoundingVolume};
use p2d::math::Vector2;
use piet::RenderContext;
use std::time::Instant;

/// Diamond (rhombus) builder for Excalidraw-style flowcharts.
#[derive(Debug, Clone)]
pub struct DiamondBuilder {
    /// Start position.
    start: Vector2,
    /// Current position.
    current: Vector2,
}

impl BuilderCreator for DiamondBuilder {
    fn start(element: Element, _now: Instant) -> Self {
        Self {
            start: element.pos,
            current: element.pos,
        }
    }
}

impl Buildable for DiamondBuilder {
    type Emit = Shape;

    fn handle_event(
        &mut self,
        event: PenEvent,
        _now: Instant,
        constraints: Constraints,
    ) -> EventResult<BuilderProgress<Self::Emit>> {
        let progress = match event {
            PenEvent::Down { element, .. } => {
                self.current = constraints.constrain(element.pos - self.start) + self.start;
                BuilderProgress::InProgress
            }
            PenEvent::Up { .. } => {
                BuilderProgress::Finished(vec![Shape::Polygon(self.state_as_diamond())])
            }
            _ => BuilderProgress::InProgress,
        };

        EventResult {
            handled: true,
            propagate: EventPropagation::Stop,
            progress,
        }
    }

    fn bounds(&self, style: &Style, zoom: f64) -> Option<Aabb> {
        Some(
            self.state_as_diamond()
                .composed_bounds(style)
                .loosened(indicators::POS_INDICATOR_RADIUS / zoom),
        )
    }

    fn draw_styled(&self, cx: &mut piet_cairo::CairoRenderContext, style: &Style, zoom: f64) {
        cx.save().unwrap();
        let diamond = self.state_as_diamond();
        diamond.draw_composed(cx, style);

        indicators::draw_pos_indicator(cx, PenState::Up, self.start, zoom);
        indicators::draw_pos_indicator(cx, PenState::Down, self.current, zoom);
        cx.restore().unwrap();
    }
}

impl DiamondBuilder {
    /// The current state as a 4-vertex diamond polygon.
    pub fn state_as_diamond(&self) -> Polygon {
        let mins = Vector2::new(
            self.start[0].min(self.current[0]),
            self.start[1].min(self.current[1]),
        );
        let maxs = Vector2::new(
            self.start[0].max(self.current[0]),
            self.start[1].max(self.current[1]),
        );
        let cx = (mins[0] + maxs[0]) * 0.5;
        let cy = (mins[1] + maxs[1]) * 0.5;

        Polygon {
            start: Vector2::new(cx, mins[1]),
            path: vec![
                Vector2::new(maxs[0], cy),
                Vector2::new(cx, maxs[1]),
                Vector2::new(mins[0], cy),
            ],
        }
    }
}

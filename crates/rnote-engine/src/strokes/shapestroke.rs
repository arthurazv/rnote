// Imports
use super::Content;
use crate::{Drawable, strokes::content};
use p2d::bounding_volume::{Aabb, BoundingVolume};
use p2d::math::Vector2;
use piet::{FontFamily, Text, TextAlignment, TextLayout, TextLayoutBuilder};
use rnote_compose::Transformable;
use rnote_compose::ext::AabbExt;
use rnote_compose::shapes::Shape;
use rnote_compose::shapes::Shapeable;
use rnote_compose::style::Composer;
use rnote_compose::{Color, Style};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename = "shape_label")]
pub struct ShapeLabel {
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "font_family")]
    pub font_family: String,
    #[serde(rename = "font_size", with = "rnote_compose::serialize::f64_dp3")]
    pub font_size: f64,
    #[serde(rename = "color")]
    pub color: Color,
}

impl Default for ShapeLabel {
    fn default() -> Self {
        Self {
            text: String::new(),
            font_family: if cfg!(target_os = "macos") {
                String::from("Noteworthy")
            } else {
                String::from("Sans")
            },
            font_size: 24.0,
            color: Color::BLACK,
        }
    }
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename = "shapestroke")]
pub struct ShapeStroke {
    #[serde(rename = "shape")]
    pub shape: Shape,
    #[serde(rename = "style")]
    pub style: Style,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "label")]
    pub label: Option<ShapeLabel>,
    #[serde(skip)]
    // since the shape can have many hitboxes, we store them and update them when the stroke geometry changes
    hitboxes: Vec<Aabb>,
}

impl Content for ShapeStroke {
    fn draw_highlight(
        &self,
        cx: &mut impl piet::RenderContext,
        total_zoom: f64,
    ) -> anyhow::Result<()> {
        const PATH_HIGHLIGHT_MIN_STROKE_WIDTH: f64 = 5.0;
        const DRAW_BOUNDS_THRESHOLD_AREA: f64 = 10_u32.pow(2) as f64;
        let bounds = self.bounds();
        let bez_path = self.shape.outline_path();

        if bounds.scale(total_zoom).volume() < DRAW_BOUNDS_THRESHOLD_AREA {
            cx.fill(bounds.to_kurbo_rect(), &content::CONTENT_HIGHLIGHT_COLOR);
        } else {
            cx.stroke_styled(
                bez_path,
                &content::CONTENT_HIGHLIGHT_COLOR,
                (PATH_HIGHLIGHT_MIN_STROKE_WIDTH / total_zoom)
                    .max(self.style.stroke_width() + 10.0 / total_zoom),
                &piet::StrokeStyle::new()
                    .line_join(piet::LineJoin::Round)
                    .line_cap(piet::LineCap::Round),
            );
        }

        Ok(())
    }

    fn update_geometry(&mut self) {
        self.hitboxes = self.gen_hitboxes_int();
    }
}

impl Drawable for ShapeStroke {
    fn draw(&self, cx: &mut impl piet::RenderContext, _image_scale: f64) -> anyhow::Result<()> {
        cx.save().map_err(|e| anyhow::anyhow!("{e:?}"))?;

        self.shape.draw_composed(cx, &self.style);

        if let Some(ref label) = self.label
            && !label.text.is_empty()
        {
            self.draw_label(cx, label);
        }

        cx.restore().map_err(|e| anyhow::anyhow!("{e:?}"))?;
        Ok(())
    }
}

impl Shapeable for ShapeStroke {
    fn bounds(&self) -> Aabb {
        match &self.style {
            Style::Smooth(options) => self.shape.composed_bounds(options),
            Style::Rough(options) => self.shape.composed_bounds(options),
            Style::Textured(_) => self.shape.bounds(),
        }
    }

    fn hitboxes(&self) -> Vec<Aabb> {
        self.hitboxes.clone()
    }

    fn outline_path(&self) -> kurbo::BezPath {
        self.shape.outline_path()
    }
}

impl Transformable for ShapeStroke {
    fn translate(&mut self, offset: Vector2) {
        self.shape.translate(offset);
    }
    fn rotate(&mut self, angle: f64, center: Vector2) {
        self.shape.rotate(angle, center);
    }
    fn scale(&mut self, scale: Vector2) {
        self.shape.scale(scale);
        // Using the geometric mean behaves the best when scaling non-uniformly.
        let scale_scalar = (scale[0] * scale[1]).sqrt();
        self.style
            .set_stroke_width(self.style.stroke_width() * scale_scalar);
        if let Some(ref mut label) = self.label {
            let clamped_scale = scale_scalar.clamp(0.1, 10.0);
            label.font_size = (label.font_size * clamped_scale).clamp(8.0, 144.0);
        }
    }
}

impl ShapeStroke {
    pub fn new(shape: Shape, style: Style) -> Self {
        let mut shapestroke = Self {
            shape,
            style,
            label: None,
            hitboxes: vec![],
        };
        shapestroke.update_geometry();

        shapestroke
    }

    pub fn default_label_for_style(style: &Style) -> ShapeLabel {
        let color = style
            .stroke_color()
            .filter(|c| c.a > 0.0)
            .unwrap_or(Color::BLACK);
        let font_family = match style {
            Style::Rough(_) if cfg!(target_os = "macos") => String::from("Noteworthy"),
            _ => String::from("Sans"),
        };
        ShapeLabel {
            text: String::new(),
            font_family,
            font_size: 24.0,
            color,
        }
    }

    pub fn label_layout_origin_and_size(&self) -> (Vector2, f64) {
        let shape_bounds = self.shape.bounds();
        let center = shape_bounds.center();
        let inner_width = (shape_bounds.extents()[0] - 20.0).max(24.0);
        (center, inner_width)
    }

    pub fn build_label_layout<T: Text>(
        &self,
        text_engine: &mut T,
        label: &ShapeLabel,
    ) -> Option<(T::TextLayout, kurbo::Point)> {
        let (center, inner_width) = self.label_layout_origin_and_size();
        let font_family = text_engine
            .font_family(&label.font_family)
            .unwrap_or(FontFamily::SANS_SERIF);
        let layout = text_engine
            .new_text_layout(label.text.clone())
            .font(font_family, label.font_size)
            .text_color(piet::Color::from(label.color))
            .alignment(TextAlignment::Center)
            .max_width(inner_width)
            .build()
            .ok()?;
        let layout_size = layout.size();
        let origin = kurbo::Point::new(
            center[0] - inner_width * 0.5,
            center[1] - layout_size.height * 0.5,
        );
        Some((layout, origin))
    }

    fn draw_label<R: piet::RenderContext>(&self, cx: &mut R, label: &ShapeLabel) {
        if let Some((layout, origin)) = self.build_label_layout(cx.text(), label) {
            cx.draw_text(&layout, origin);
        }
    }

    fn gen_hitboxes_int(&self) -> Vec<Aabb> {
        let width = self.style.stroke_width();

        self.shape
            .hitboxes()
            .into_iter()
            .map(|hitbox| hitbox.loosened(width * 0.5))
            .collect()
    }
}

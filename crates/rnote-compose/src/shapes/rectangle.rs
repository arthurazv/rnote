// Imports
use super::Line;
use crate::Transformable;
use crate::ext::{AabbExt, DAffine2Ext};
use crate::shapes::Shapeable;
use kurbo::Shape as KurboShape;
use p2d::bounding_volume::Aabb;
use p2d::glamx::DAffine2;
use p2d::math::Vector2;
use p2d::shape::Cuboid;
use serde::{Deserialize, Serialize};

fn is_zero_corner_radius(r: &f64) -> bool {
    *r <= 0.0
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default, rename = "rectangle")]
/// A rectangle.
pub struct Rectangle {
    #[serde(rename = "cuboid", with = "crate::serialize::p2d_cuboid_dp3")]
    /// The cuboid, specifies the extents.
    pub cuboid: Cuboid,
    /// The affine transform of the center of the rectangle.
    #[serde(
        rename = "affine",
        alias = "transform",
        with = "crate::serialize::glam_daffine2_f64_dp3"
    )]
    pub affine: DAffine2,
    /// Optional corner radius for Excalidraw-style rounded rectangles (0.0 for sharp corners).
    #[serde(
        default,
        skip_serializing_if = "is_zero_corner_radius",
        rename = "corner_radius"
    )]
    pub corner_radius: f64,
}

impl Default for Rectangle {
    fn default() -> Self {
        Self {
            cuboid: Cuboid::new(Vector2::ZERO),
            affine: DAffine2::IDENTITY,
            corner_radius: 0.0,
        }
    }
}

impl Shapeable for Rectangle {
    fn bounds(&self) -> Aabb {
        self.affine.transform_aabb(self.cuboid.local_aabb())
    }

    fn hitboxes(&self) -> Vec<Aabb> {
        self.outline_lines()
            .into_iter()
            .flat_map(|line| line.hitboxes())
            .collect()
    }

    fn outline_path(&self) -> kurbo::BezPath {
        self.affine.to_kurbo() * self.local_outline_path()
    }
}

impl Transformable for Rectangle {
    fn translate(&mut self, offset: Vector2) {
        self.affine.append_translation_mut(offset);
    }

    fn rotate(&mut self, angle: f64, center: Vector2) {
        self.affine.append_rotation_wrt_center_mut(angle, center)
    }

    fn scale(&mut self, scale: Vector2) {
        self.affine.append_scale_mut(scale);
    }
}

impl Rectangle {
    /// Outline path in local (untransformed, centered) coordinates.
    pub fn local_outline_path(&self) -> kurbo::BezPath {
        let hx = self.cuboid.half_extents[0].abs();
        let hy = self.cuboid.half_extents[1].abs();
        let clamped_r = self.corner_radius.clamp(0.0, hx.min(hy) * 0.45);
        if clamped_r > 0.5 {
            kurbo::RoundedRect::new(-hx, -hy, hx, hy, clamped_r).to_path(0.25)
        } else {
            kurbo::BezPath::from_vec(vec![
                kurbo::PathEl::MoveTo(kurbo::Point::new(-hx, -hy)),
                kurbo::PathEl::LineTo(kurbo::Point::new(hx, -hy)),
                kurbo::PathEl::LineTo(kurbo::Point::new(hx, hy)),
                kurbo::PathEl::LineTo(kurbo::Point::new(-hx, hy)),
                kurbo::PathEl::ClosePath,
            ])
        }
    }

    /// Construct from center and half extents
    pub fn from_half_extents(center: Vector2, half_extents: Vector2) -> Self {
        let cuboid = Cuboid::new(half_extents);
        let affine = DAffine2::from_translation(center);

        Self {
            cuboid,
            affine,
            corner_radius: 0.0,
        }
    }

    /// Construct from corners across from each other.
    pub fn from_corners(first: Vector2, second: Vector2) -> Self {
        Self::from_corners_rounded(first, second, 0.0)
    }

    /// Construct from corners across from each other with rounded corners.
    pub fn from_corners_rounded(first: Vector2, second: Vector2, corner_radius: f64) -> Self {
        let half_extents = (second - first).abs() * 0.5;
        let center = first + (second - first) * 0.5;
        let cuboid = Cuboid::new(half_extents);
        let affine = DAffine2::from_translation(center);

        Self {
            cuboid,
            affine,
            corner_radius: corner_radius.max(0.0),
        }
    }

    /// Construct from bounds.
    pub fn from_p2d_aabb(mut bounds: Aabb) -> Self {
        bounds.ensure_positive();
        let cuboid = Cuboid::new(bounds.half_extents());
        let affine = DAffine2::from_translation(bounds.center());

        Self {
            cuboid,
            affine,
            corner_radius: 0.0,
        }
    }

    /// The outlines of the rect.
    pub fn outline_lines(&self) -> [Line; 4] {
        let upper_left = self.affine.transform_point2(Vector2::new(
            -self.cuboid.half_extents[0],
            -self.cuboid.half_extents[1],
        ));
        let upper_right = self.affine.transform_point2(Vector2::new(
            self.cuboid.half_extents[0],
            -self.cuboid.half_extents[1],
        ));
        let lower_left = self.affine.transform_point2(Vector2::new(
            -self.cuboid.half_extents[0],
            self.cuboid.half_extents[1],
        ));
        let lower_right = self.affine.transform_point2(Vector2::new(
            self.cuboid.half_extents[0],
            self.cuboid.half_extents[1],
        ));

        [
            Line {
                start: upper_left,
                end: lower_left,
            },
            Line {
                start: lower_left,
                end: lower_right,
            },
            Line {
                start: lower_right,
                end: upper_right,
            },
            Line {
                start: upper_right,
                end: upper_left,
            },
        ]
    }
}

//! The document: a base image, an optional crop and the ordered objects.

use serde::{Deserialize, Serialize};

use crate::command::{Command, CommandError};
use crate::geom::{Point, Rect};
use crate::measure::TextMeasure;
use crate::object::{Object, ObjectId, Shape};

/// The version written into every document. Readers refuse a newer one.
pub const DOCUMENT_VERSION: u32 = 1;

/// Size of the image the document annotates. Names match the core contract.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BaseImage {
    /// Width in pixels.
    pub width_px: u32,
    /// Height in pixels.
    pub height_px: u32,
    /// Pixels per point of the display it was captured on (2.0 on Retina).
    /// Not used for geometry: all coordinates are pixels.
    pub scale: f64,
}

impl BaseImage {
    /// The whole image as a rectangle at the origin.
    pub fn rect(&self) -> Rect {
        Rect::new(
            0.0,
            0.0,
            f64::from(self.width_px),
            f64::from(self.height_px),
        )
    }
}

/// An annotated still. Objects are in paint order: the first is at the back.
///
/// JSON: `{"version":1,"base":{"width_px","height_px","scale"},"crop":Rect|null,`
/// `"objects":[Object],"next_id":n}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    /// Format version, [`DOCUMENT_VERSION`].
    pub version: u32,
    /// The image under the annotations.
    pub base: BaseImage,
    /// The part of the image that is exported, or `None` for all of it.
    /// Always whole pixels inside the image.
    #[serde(default)]
    pub crop: Option<Rect>,
    /// The objects, back to front.
    #[serde(default)]
    pub objects: Vec<Object>,
    /// The id the next added object gets. It only grows; a
    /// [`History`](crate::History) keeps it growing across undo, so an id is
    /// never reused.
    #[serde(default = "first_id")]
    pub next_id: u64,
}

fn first_id() -> u64 {
    1
}

/// Why a document read from JSON was refused.
#[derive(Debug, thiserror::Error)]
pub enum DocumentError {
    /// The text is not a document.
    #[error("not a document: {0}")]
    Json(#[from] serde_json::Error),
    /// Written by a newer ShowOff.
    #[error("document version {0} is newer than this build reads ({DOCUMENT_VERSION})")]
    Version(u32),
    /// Two objects share an id, an id is not below `next_id`, the crop is
    /// outside the image, or a shape holds a bad number.
    #[error("document is inconsistent: {0}")]
    Invalid(String),
}

impl Document {
    /// An empty document over an image of the given size.
    pub fn new(width_px: u32, height_px: u32, scale: f64) -> Self {
        Self {
            version: DOCUMENT_VERSION,
            base: BaseImage {
                width_px,
                height_px,
                scale,
            },
            crop: None,
            objects: Vec::new(),
            next_id: first_id(),
        }
    }

    /// The document as JSON.
    pub fn to_json(&self) -> String {
        // Serialising plain structs of numbers, strings and vectors cannot
        // fail; an empty object would only appear if serde itself broke.
        serde_json::to_string(self).unwrap_or_else(|_| String::from("{}"))
    }

    /// Read a document from JSON and check it.
    pub fn from_json(json: &str) -> Result<Self, DocumentError> {
        let doc: Document = serde_json::from_str(json)?;
        if doc.version > DOCUMENT_VERSION {
            return Err(DocumentError::Version(doc.version));
        }
        doc.check().map_err(DocumentError::Invalid)?;
        Ok(doc)
    }

    /// Check the invariants every command keeps: unique ids below
    /// `next_id`, valid shapes, a crop inside the image, and on video
    /// in before out and keys of known props, finite and sorted by time.
    pub fn check(&self) -> Result<(), String> {
        let mut seen = std::collections::HashSet::new();
        for o in &self.objects {
            if !seen.insert(o.id) {
                return Err(format!("id {} appears twice", o.id.0));
            }
            if o.id.0 >= self.next_id {
                return Err(format!(
                    "id {} is not below next_id {}",
                    o.id.0, self.next_id
                ));
            }
            o.shape
                .validate()
                .map_err(|e| format!("object {}: {e}", o.id.0))?;
            if let (Some(i), Some(out)) = (o.in_us, o.out_us)
                && i >= out
            {
                return Err(format!("object {}: in_us is not before out_us", o.id.0));
            }
            for (prop, keys) in &o.keys {
                if !crate::ANIMATED_PROPS.contains(&prop.as_str()) {
                    return Err(format!("object {}: unknown animated prop {prop:?}", o.id.0));
                }
                if keys.iter().any(|k| !k.value.is_finite())
                    || !keys.windows(2).all(|w| w[0].t_us < w[1].t_us)
                {
                    return Err(format!(
                        "object {}: keys of {prop:?} are not finite and sorted",
                        o.id.0
                    ));
                }
            }
        }
        if !(self.base.scale.is_finite() && self.base.scale > 0.0) {
            return Err("base scale must be positive".into());
        }
        if let Some(c) = self.crop
            && self.fit_crop(c) != Some(c)
        {
            return Err("crop is not a whole-pixel rectangle inside the image".into());
        }
        Ok(())
    }

    /// The object with this id.
    pub fn object(&self, id: ObjectId) -> Option<&Object> {
        self.objects.iter().find(|o| o.id == id)
    }

    /// Position of the object in paint order (0 is the back).
    pub fn index_of(&self, id: ObjectId) -> Option<usize> {
        self.objects.iter().position(|o| o.id == id)
    }

    /// The number a step badge shows: its 1-based position among the step
    /// badges in paint order. `None` if `id` is not a step badge. Derived on
    /// every call, so removing or reordering badges renumbers the rest.
    pub fn step_number(&self, id: ObjectId) -> Option<u32> {
        let mut n = 0u32;
        for o in &self.objects {
            if matches!(o.shape, Shape::Step(_)) {
                n += 1;
                if o.id == id {
                    return Some(n);
                }
            }
        }
        None
    }

    /// Every step badge with its number, in paint order.
    pub fn step_numbers(&self) -> Vec<(ObjectId, u32)> {
        self.objects
            .iter()
            .filter(|o| matches!(o.shape, Shape::Step(_)))
            .zip(1u32..)
            .map(|(o, n)| (o.id, n))
            .collect()
    }

    /// The area an object can paint, or `None` for an unknown id. See
    /// [`Shape::bounds`].
    pub fn bounds(&self, id: ObjectId) -> Option<Rect> {
        self.object(id).map(|o| o.shape.bounds())
    }

    /// The frontmost object a click at `p` selects, with `tolerance` pixels
    /// of slack. See [`Shape::hit`].
    pub fn object_at(&self, p: Point, tolerance: f64) -> Option<ObjectId> {
        self.objects
            .iter()
            .rev()
            .find(|o| o.shape.hit(p, tolerance))
            .map(|o| o.id)
    }

    /// Every object a click at `p` would select, front to back.
    pub fn objects_at(&self, p: Point, tolerance: f64) -> Vec<ObjectId> {
        self.objects
            .iter()
            .rev()
            .filter(|o| o.shape.hit(p, tolerance))
            .map(|o| o.id)
            .collect()
    }

    /// Every object's bounds in paint order (back to front), with text and
    /// callouts sized by `measure`. See [`Shape::bounds_with`].
    pub fn bounds_with(&self, measure: &dyn TextMeasure) -> Vec<(ObjectId, Rect)> {
        self.objects
            .iter()
            .map(|o| (o.id, o.shape.bounds_with(measure)))
            .collect()
    }

    /// Every object a click at `p` would select, front to back, with text
    /// and callouts sized by `measure`. See [`Shape::hit_with`].
    pub fn objects_at_with(
        &self,
        p: Point,
        tolerance: f64,
        measure: &dyn TextMeasure,
    ) -> Vec<ObjectId> {
        self.objects
            .iter()
            .rev()
            .filter(|o| o.shape.hit_with(p, tolerance, measure))
            .map(|o| o.id)
            .collect()
    }

    /// The exported area in base-image pixels: the crop, or the whole image.
    pub fn output_rect(&self) -> Rect {
        self.crop.unwrap_or_else(|| self.base.rect())
    }

    /// Size of the exported image in pixels.
    pub fn output_size_px(&self) -> (u32, u32) {
        let r = self.output_rect();
        (r.w.round().max(1.0) as u32, r.h.round().max(1.0) as u32)
    }

    /// `crop` rounded to whole pixels and clipped to the image, or `None`
    /// when nothing of it is left.
    pub fn fit_crop(&self, crop: Rect) -> Option<Rect> {
        if !crop.is_finite() {
            return None;
        }
        let c = crop.normalized();
        let whole = Rect::from_points(
            Point::new(c.x.round(), c.y.round()),
            Point::new(c.right().round(), c.bottom().round()),
        );
        whole.intersect(self.base.rect())
    }

    /// Apply one command. On an error the document is unchanged. Returns the
    /// id of the object the command added or touched, if any.
    pub fn apply(&mut self, command: &Command) -> Result<Option<ObjectId>, CommandError> {
        match command {
            Command::Add { shape, index } => {
                shape
                    .validate()
                    .map_err(|e| CommandError::InvalidShape { reason: e.into() })?;
                let at = index.unwrap_or(self.objects.len());
                if at > self.objects.len() {
                    return Err(CommandError::IndexOutOfRange {
                        index: at,
                        len: self.objects.len(),
                    });
                }
                let id = ObjectId(self.next_id);
                self.next_id += 1;
                self.objects.insert(at, Object::new(id, shape.clone()));
                Ok(Some(id))
            }
            Command::Update { id, shape } => {
                shape
                    .validate()
                    .map_err(|e| CommandError::InvalidShape { reason: e.into() })?;
                let i = self
                    .index_of(*id)
                    .ok_or(CommandError::UnknownObject { id: *id })?;
                self.objects[i].shape = shape.clone();
                Ok(Some(*id))
            }
            Command::Move { id, dx, dy } => {
                if !(dx.is_finite() && dy.is_finite()) {
                    return Err(CommandError::InvalidShape {
                        reason: "coordinates must be finite".into(),
                    });
                }
                let i = self
                    .index_of(*id)
                    .ok_or(CommandError::UnknownObject { id: *id })?;
                self.objects[i].shape.translate(*dx, *dy);
                Ok(Some(*id))
            }
            Command::Remove { id } => {
                let i = self
                    .index_of(*id)
                    .ok_or(CommandError::UnknownObject { id: *id })?;
                self.objects.remove(i);
                Ok(Some(*id))
            }
            Command::Reorder { id, index } => {
                let i = self
                    .index_of(*id)
                    .ok_or(CommandError::UnknownObject { id: *id })?;
                if *index >= self.objects.len() {
                    return Err(CommandError::IndexOutOfRange {
                        index: *index,
                        len: self.objects.len(),
                    });
                }
                let o = self.objects.remove(i);
                self.objects.insert(*index, o);
                Ok(Some(*id))
            }
            Command::SetCrop { crop } => {
                self.crop = match crop {
                    None => None,
                    Some(c) => Some(self.fit_crop(*c).ok_or(CommandError::InvalidCrop)?),
                };
                Ok(None)
            }
            Command::Clear => {
                self.objects.clear();
                Ok(None)
            }
        }
    }
}

//! Host API v2: viewport requests as data (capability `viewport`).
//!
//! `viewport(panel_id, state)` returns a [`ViewportRequest`]. It holds only while that panel is
//! open and is asked for again after every event and document change; the host draws it, answers
//! a pick with [`crate::UiEvent::Picked`] and drops everything when the panel closes or the
//! add-on is switched off.

use serde::{Deserialize, Serialize};

use crate::ui::{is_color, seq, NodeFilter};
use crate::limits;

/// A place in the scene: exactly one of `node`, `bone`, `point`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    /// Node id (centre of its geometry, else its origin).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<usize>,
    /// Bone / node name, case-insensitive, `[ ]` around it ignored (its origin).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bone: Option<String>,
    /// World point (scene units, metres).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<[f32; 3]>,
}

impl Anchor {
    pub fn node(n: usize) -> Anchor {
        Anchor { node: Some(n), ..Default::default() }
    }
    fn check(&self) -> Result<(), String> {
        let n = self.node.is_some() as u8 + self.bone.is_some() as u8 + self.point.is_some() as u8;
        if n != 1 {
            return Err("an overlay place needs exactly one of `node`, `bone`, `point`".into());
        }
        if self.point.is_some_and(|p| p.iter().any(|x| !x.is_finite())) {
            return Err("an overlay point is not a finite number".into());
        }
        Ok(())
    }
}

fn blue() -> String {
    "#4C8DFF".into()
}

/// One 2D / line overlay drawn over the model. Colours are `#RRGGBB`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Overlay {
    Line {
        from: Anchor,
        to: Anchor,
        #[serde(default = "blue")]
        color: String,
    },
    /// Screen-space ring, or a world-size one when `radius` (metres) is given.
    Ring {
        at: Anchor,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        radius: Option<f32>,
        #[serde(default = "blue")]
        color: String,
    },
    Label {
        at: Anchor,
        text: String,
        #[serde(default = "blue")]
        color: String,
    },
    Marker {
        at: Anchor,
        #[serde(default = "blue")]
        color: String,
    },
}

/// Display override of one node (its geometry only, not its children unless `subtree`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeDisplay {
    pub node: usize,
    /// Also every node below it.
    #[serde(default)]
    pub subtree: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<String>,
    #[serde(default)]
    pub hide: bool,
    /// Drawn see-through.
    #[serde(default)]
    pub ghost: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PickKind {
    /// Click a part.
    #[default]
    Node,
    /// Click a point on a surface.
    Point,
}

/// "Click a node / a point": the host shows `prompt`, waits for a click and answers with
/// `picked` (or `pick_cancelled`). The request stays while the script returns it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PickRequest {
    /// Comes back in the event.
    pub id: String,
    #[serde(default)]
    pub kind: PickKind,
    pub prompt: String,
    #[serde(default)]
    pub filter: NodeFilter,
}

/// Everything an open panel asks the viewport to show.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewportRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pick: Option<PickRequest>,
    #[serde(default, deserialize_with = "seq")]
    pub overlays: Vec<Overlay>,
    #[serde(default, deserialize_with = "seq")]
    pub display: Vec<NodeDisplay>,
}

impl ViewportRequest {
    pub fn is_empty(&self) -> bool {
        self.pick.is_none() && self.overlays.is_empty() && self.display.is_empty()
    }

    /// Limits, colours, and node ids below `nodes` (the scene's node count).
    pub fn validate(&self, nodes: usize) -> Result<(), String> {
        if self.overlays.len() > limits::OVERLAYS {
            return Err(format!("{} overlays (at most {})", self.overlays.len(), limits::OVERLAYS));
        }
        if self.display.len() > limits::DISPLAY {
            return Err(format!("{} display overrides (at most {})", self.display.len(), limits::DISPLAY));
        }
        let color = |c: &str| if is_color(c) { Ok(()) } else { Err(format!("colour {c:?} is not #RRGGBB")) };
        let node = |n: usize| if n < nodes { Ok(()) } else { Err(format!("node {n} does not exist")) };
        let at = |a: &Anchor| {
            a.check()?;
            a.node.map_or(Ok(()), node)
        };
        for o in &self.overlays {
            match o {
                Overlay::Line { from, to, color: c } => {
                    at(from)?;
                    at(to)?;
                    color(c)?;
                }
                Overlay::Ring { at: a, radius, color: c } => {
                    at(a)?;
                    color(c)?;
                    if radius.is_some_and(|r| !(r > 0.0 && r <= 100.0)) {
                        return Err("ring radius must be above 0 and at most 100 m".into());
                    }
                }
                Overlay::Label { at: a, text, color: c } => {
                    at(a)?;
                    color(c)?;
                    if text.len() > limits::OVERLAY_TEXT {
                        return Err(format!("an overlay label is longer than {} bytes", limits::OVERLAY_TEXT));
                    }
                }
                Overlay::Marker { at: a, color: c } => {
                    at(a)?;
                    color(c)?;
                }
            }
        }
        for d in &self.display {
            node(d.node)?;
            d.tint.as_deref().map_or(Ok(()), color)?;
        }
        if let Some(p) = &self.pick {
            if p.id.is_empty() || p.id.len() > limits::ID || p.prompt.is_empty() || p.prompt.len() > limits::TEXT {
                return Err("a pick request needs an id and a prompt".into());
            }
        }
        Ok(())
    }
}

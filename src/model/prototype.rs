use super::{Node, NodeId};
use crate::geom::Rect;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prototype {
    pub states: Vec<State>,
    pub start: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flow_start: bool,
}

impl Prototype {
    pub fn remap_layers(
        &mut self,
        ids: &std::collections::HashMap<NodeId, NodeId>,
        same_page: bool,
    ) {
        self.flow_start = false;
        for state in &mut self.states {
            state.links = std::mem::take(&mut state.links)
                .into_iter()
                .filter_map(|(id, target)| {
                    let source = *ids.get(&id)?;
                    let destination = ids.get(&target).copied().or(same_page.then_some(target))?;
                    Some((source, destination))
                })
                .collect();
            state.layers = std::mem::take(&mut state.layers)
                .into_iter()
                .filter_map(|(id, value)| ids.get(&id).map(|&new| (new, value)))
                .collect();
            state.clicks = std::mem::take(&mut state.clicks)
                .into_iter()
                .filter_map(|(id, value)| ids.get(&id).map(|&new| (new, value)))
                .collect();
        }
    }
}

impl Default for Prototype {
    fn default() -> Self {
        Self {
            states: vec![State {
                name: "Default".into(),
                ..State::default()
            }],
            start: 0,
            flow_start: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub name: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layers: BTreeMap<NodeId, LayerOverride>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub clicks: BTreeMap<NodeId, Transition>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub links: BTreeMap<NodeId, NodeId>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct LayerOverride {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub opacity: Option<f64>,
    pub radius: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub target: usize,
    pub duration_ms: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub bounds: Rect,
    pub opacity: f64,
    pub radius: f64,
}

impl Pose {
    pub fn from_node(node: &Node, change: LayerOverride) -> Self {
        let bounds = node.rect;
        Self {
            bounds: Rect::new(
                change.x.unwrap_or(bounds.x),
                change.y.unwrap_or(bounds.y),
                change.width.unwrap_or(bounds.w),
                change.height.unwrap_or(bounds.h),
            ),
            opacity: change.opacity.unwrap_or(node.style.opacity),
            radius: change.radius.unwrap_or(node.style.corner_radius),
        }
    }

    pub fn interpolate(self, to: Self, fraction: f64) -> Self {
        let blend = |a, b| a + (b - a) * fraction;
        Self {
            bounds: Rect::new(
                blend(self.bounds.x, to.bounds.x),
                blend(self.bounds.y, to.bounds.y),
                blend(self.bounds.w, to.bounds.w),
                blend(self.bounds.h, to.bounds.h),
            ),
            opacity: blend(self.opacity, to.opacity),
            radius: blend(self.radius, to.radius),
        }
    }

    pub fn apply(self, node: &mut Node, base: &Node) {
        if node.rect != self.bounds {
            node.rect = base.rect;
            node.kind = base.kind.clone();
            if base.rect != self.bounds {
                node.set_rect_scaling(self.bounds);
            }
        }
        node.style.opacity = self.opacity;
        node.style.corner_radius = self.radius;
        node.style.radii = if self.radius == base.style.corner_radius {
            base.style.radii
        } else {
            None
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_page_copy_drops_unmapped_links() {
        let mut flow = Prototype {
            flow_start: true,
            ..Prototype::default()
        };
        flow.states[0]
            .links
            .extend([(NodeId(1), NodeId(3)), (NodeId(2), NodeId(4))]);
        flow.remap_layers(
            &[
                (NodeId(1), NodeId(11)),
                (NodeId(2), NodeId(12)),
                (NodeId(3), NodeId(13)),
            ]
            .into(),
            false,
        );
        assert_eq!(flow.states[0].links, [(NodeId(11), NodeId(13))].into());
        assert!(!flow.flow_start);
    }
}

use super::*;
use crate::desktop::ornament::Box2;

pub struct Scene {
    pub labels: Vec<(&'static str, Box2)>,
    pub nodes: Vec<(String, Box2)>,
    pub module_list: Box2,
    pub tooltip: Box2,
    pub schema: Box2,
}

pub fn demo_scene(_panel: (f32, f32), _sizes: [(f32, f32); 4], _tip_size: (f32, f32)) -> Result<Scene, &'static str> {
    Err("not_implemented")
}

pub fn place_tip(_at: (f32, f32), _node: Box2, _panel: (f32, f32), _size: (f32, f32), _obstacles: &[Box2]) -> Result<Box2, &'static str> {
    Err("not_implemented")
}

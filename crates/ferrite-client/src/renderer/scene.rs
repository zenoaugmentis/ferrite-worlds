use std::ops::Range;

use glam::{Mat4, Vec3};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scene {
    Sky,
    Triangle,
    Square,
    Cube,
    #[default]
    Overlap,
}

impl Scene {
    // All four meshes share the same buffers. Cube reuses the front block of Overlap.
    pub fn indices(self) -> Range<u32> {
        match self {
            Self::Sky => 0..0,
            Self::Triangle => 0..3,
            Self::Square => 3..9,
            Self::Cube => 9..45,
            Self::Overlap => 9..117,
        }
    }

    pub fn view_projection(self, aspect: f32) -> Mat4 {
        let (target, offset) = match self {
            Self::Cube => (Vec3::ZERO, Vec3::new(1.7, 1.35, 2.3)),
            Self::Overlap => (Vec3::new(-0.4, -0.06, -0.36), Vec3::new(2.65, 2.1, 3.55)),
            _ => (Vec3::ZERO, Vec3::Z * 3.2),
        };
        let view = glam::camera::rh::view::look_at_mat4(target + offset, target, Vec3::Y);
        // Keep the smaller dimension's field of view fixed in portrait and landscape.
        let fov_y = 2.0 * (0.4 / aspect.min(1.0)).atan();
        // wgpu uses Y-up and a 0..1 depth range on every backend.
        glam::camera::rh::proj::directx::perspective(fov_y, aspect, 0.1, 100.0) * view
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    position: [f32; 3],
    uv: [f32; 2],
    color: [u8; 4],
}

impl Vertex {
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: size_of::<Self>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Unorm8x4],
    };
}

type Color = [u8; 4];
const COPPER: [Color; 3] = [[255, 184, 96, 255], [246, 116, 56, 255], [183, 63, 42, 255]];
const TEAL: [Color; 3] = [
    [109, 232, 209, 255],
    [29, 169, 166, 255],
    [18, 103, 128, 255],
];
const INDIGO: [Color; 3] = [[146, 155, 247, 255], [86, 93, 197, 255], [52, 54, 140, 255]];

pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u16>,
}

impl Mesh {
    pub fn demo() -> Self {
        let mut mesh = Self {
            vertices: Vec::new(),
            indices: vec![0, 1, 2],
        };
        for (position, color) in [
            ([-0.95, -0.75, 0.0], TEAL[1]),
            ([0.95, -0.75, 0.0], INDIGO[1]),
            ([0.0, 0.9, 0.0], COPPER[0]),
        ] {
            mesh.vertices.push(Vertex {
                position,
                uv: [0.5; 2],
                color,
            });
        }
        mesh.quad(Vec3::ZERO, Vec3::X * 0.8, Vec3::Y * 0.8, TEAL[1]);
        // Draw the nearest cube first. Without depth testing the other two paint over it.
        mesh.cube(Vec3::ZERO, COPPER);
        mesh.cube(Vec3::new(-1.12, 0.10, 0.0), TEAL);
        mesh.cube(Vec3::new(0.0, 0.27, -1.12), INDIGO);
        mesh
    }

    fn cube(&mut self, center: Vec3, [top, front, side]: [Color; 3]) {
        for (u, v, color) in [
            (Vec3::X, Vec3::Y, front),
            (Vec3::Y, Vec3::Z, side),
            (Vec3::Z, Vec3::X, top),
        ] {
            let normal = u.cross(v);
            for sign in [1.0, -1.0] {
                self.quad(
                    center + normal * (sign * 0.5),
                    u * (sign * 0.5),
                    v * 0.5,
                    color,
                );
            }
        }
    }

    fn quad(&mut self, center: Vec3, u: Vec3, v: Vec3, color: Color) {
        let base = self.vertices.len() as u16;
        for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
            self.vertices.push(Vertex {
                position: (center + u * x + v * y).to_array(),
                uv: [0.5 * (x + 1.), 0.5 * (y + 1.)],
                color,
            });
        }
        self.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_indices_address_the_expected_vertices() {
        let mesh = Mesh::demo();
        assert_eq!(size_of::<Vertex>(), 24);
        assert_eq!(mesh.vertices.len(), 3 + 4 + 3 * 24);
        assert_eq!(mesh.indices.len(), Scene::Overlap.indices().end as usize);
        for (scene, vertices, triangles) in [
            (Scene::Triangle, 0..3, 1),
            (Scene::Square, 3..7, 2),
            (Scene::Cube, 7..31, 12),
            (Scene::Overlap, 7..79, 36),
        ] {
            let indices = scene.indices();
            assert_eq!(indices.len(), triangles * 3);
            for i in indices {
                assert!(vertices.contains(&mesh.indices[i as usize]));
            }
        }
    }

    #[test]
    fn all_cube_triangles_face_outward() {
        let mesh = Mesh::demo();
        let indices: Vec<_> = Scene::Cube
            .indices()
            .map(|i| mesh.indices[i as usize])
            .collect();
        for tri in indices.as_chunks::<3>().0 {
            let [a, b, c] =
                [0, 1, 2].map(|i| Vec3::from_array(mesh.vertices[tri[i] as usize].position));
            let normal = (b - a).cross(c - a);
            assert_eq!(normal.length_squared(), 1.0);
            assert_eq!(normal.dot(a), 0.5);
        }
    }

    #[test]
    fn all_scenes_fit_the_webgpu_clip_volume() {
        let mesh = Mesh::demo();
        for aspect in [16.0 / 9.0, 1.0, 9.0 / 16.0] {
            for scene in [Scene::Triangle, Scene::Square, Scene::Cube, Scene::Overlap] {
                let matrix = scene.view_projection(aspect);
                for i in scene.indices() {
                    let vertex = mesh.vertices[mesh.indices[i as usize] as usize];
                    let p = matrix.project_point3(Vec3::from_array(vertex.position));
                    assert!(
                        p.x.abs() < 1.0 && p.y.abs() < 1.0 && (0.0..1.0).contains(&p.z),
                        "{scene:?}: {p:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn resize_preserves_square_and_depth_increases_with_distance() {
        for aspect in [0.5, 1.0, 2.0] {
            let m = Scene::Square.view_projection(aspect);
            let across = m.project_point3(Vec3::X).x * aspect;
            let up = m.project_point3(Vec3::Y).y;
            assert!((across - up).abs() < 1e-5);
            assert!(m.project_point3(Vec3::Z).z < m.project_point3(-Vec3::Z).z);
        }
    }
}

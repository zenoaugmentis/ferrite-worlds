use glam::{Mat4, Vec3};

const MAX_PITCH: f32 = 89.0_f32.to_radians();
const RADIANS_PER_COUNT: f32 = 0.12_f32.to_radians();

#[derive(Clone, Copy)]
pub struct Camera {
    position: Vec3,
    yaw: f32,
    pitch: f32,
}

impl Camera {
    pub fn looking_at(position: Vec3, target: Vec3) -> Self {
        let direction = (target - position).normalize();
        Self {
            position,
            yaw: direction.x.atan2(-direction.z),
            pitch: direction.y.asin().clamp(-MAX_PITCH, MAX_PITCH),
        }
    }

    // Raw deltas already represent displacement. Only keyboard motion uses elapsed time.
    pub fn turn(&mut self, (dx, dy): (f64, f64)) {
        let yaw = self.yaw + dx as f32 * RADIANS_PER_COUNT;
        let pitch = self.pitch - dy as f32 * RADIANS_PER_COUNT;
        if yaw.is_finite() && pitch.is_finite() {
            self.yaw = yaw % std::f32::consts::TAU;
            self.pitch = pitch.clamp(-MAX_PITCH, MAX_PITCH);
        }
    }

    fn forward(self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(sy * cp, sp, -cy * cp)
    }

    pub fn fly(&mut self, input: Vec3, distance: f32) {
        let forward = self.forward();
        let right = forward.cross(Vec3::Y).normalize();
        let direction = right * input.x + Vec3::Y * input.y + forward * input.z;
        self.position += direction.normalize_or_zero() * distance;
    }

    pub fn view_projection(self, aspect: f32) -> Mat4 {
        let view = glam::camera::rh::view::look_to_mat4(self.position, self.forward(), Vec3::Y);
        // Keep the smaller dimension's field of view fixed in portrait and landscape.
        let fov_y = 2.0 * (0.4 / aspect.min(1.0)).atan();
        // wgpu uses Y-up and a 0..1 depth range on every backend.
        glam::camera::rh::proj::directx::perspective(fov_y, aspect, 0.1, 100.0) * view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_motion_turns_right_and_up_without_frame_scaling() {
        let mut camera = Camera::looking_at(Vec3::ZERO, Vec3::NEG_Z);
        let mut split = camera;
        camera.turn((750.0, -250.0));
        for _ in 0..10 {
            split.turn((75.0, -25.0));
        }
        let expected = Vec3::new(30_f32.to_radians().cos(), 0.5, 0.0);
        assert!(camera.forward().abs_diff_eq(expected, 1e-5));
        assert!(split.forward().abs_diff_eq(expected, 1e-5));
        camera.fly(Vec3::Z, 1.0);
        assert!(camera.position.abs_diff_eq(expected, 1e-5));
        camera.fly(Vec3::X, 1.0);
        assert!(camera.position.abs_diff_eq(expected + Vec3::Z, 1e-5));
    }

    #[test]
    fn pitch_never_flips_or_breaks_the_view() {
        let mut camera = Camera::looking_at(Vec3::ZERO, Vec3::NEG_Z);
        for sign in [-1.0, 1.0] {
            camera.turn((50000.0, -sign * 50000.0));
            assert_eq!(camera.pitch, sign as f32 * MAX_PITCH);
            camera.fly(Vec3::X, 1.0);
            assert!(camera.view_projection(1.0).is_finite());
        }
    }

    #[test]
    fn diagonal_speed_is_bounded_and_lift_is_world_vertical() {
        let mut camera = Camera::looking_at(Vec3::ZERO, Vec3::new(1.0, 0.7, -1.0));
        camera.fly(Vec3::Y, 1.0);
        assert_eq!(camera.position, Vec3::Y);
        camera.fly(Vec3::ONE, 2.0);
        assert!((camera.position.distance(Vec3::Y) - 2.0).abs() < 1e-5);
        let position = camera.position;
        camera.fly(Vec3::ZERO, 10.0);
        assert_eq!(camera.position, position);
    }
}

// SPDX-FileCopyrightText: 2026 Jean-Pierre De Jesus DIAZ <me@jeandudey.tech>
// SPDX-License-Identifier: GPL-3.0-or-later

use aurascan_oneeurofilter::{QuatFilter, Vec3Filter};
use glam::{DQuat, EulerRot};
use gtk::glib;

/// Pose of the selected head, as seen by the camera.
#[derive(Debug, Clone, Copy, PartialEq, glib::Boxed)]
#[boxed_type(name = "AscHeadPose")]
pub struct HeadPose {
    /// Yaw in degrees.
    pub yaw: f64,
    /// Pitch in degrees.
    pub pitch: f64,
    /// Roll in degrees.
    pub roll: f64,
    /// Position in meters, in camera coordinates: x to the right, y down and z away from the
    /// camera.
    pub translation: Option<[f64; 3]>,
}

impl HeadPose {
    /// Reads the pose from the metadata of a buffer at the end of the inference branch.
    ///
    /// Returns `None` if no face is selected: the angles are then computed from the whole frame
    /// and are meaningless.
    pub(crate) fn from_buffer(buffer: &gst::BufferRef) -> Option<Self> {
        gst::meta::CustomMeta::from_buffer(buffer, "SelectedFaceMeta").ok()?;

        let angles = gst::meta::CustomMeta::from_buffer(buffer, "EulerAnglesMeta").ok()?;
        let angle = |name| angles.structure().get::<f32>(name).ok().map(f64::from);

        let translation = gst::meta::CustomMeta::from_buffer(buffer, "PnpResultMeta")
            .ok()
            .and_then(|meta| {
                let structure = meta.structure();
                Some([
                    structure.get::<f64>("x").ok()?,
                    structure.get::<f64>("y").ok()?,
                    structure.get::<f64>("z").ok()?,
                ])
            });

        Some(Self {
            yaw: angle("yaw")?,
            pitch: angle("pitch")?,
            roll: angle("roll")?,
            translation,
        })
    }
}

/// Removes the jitter from a stream of head poses with one euro filters.
#[derive(Debug)]
pub(crate) struct HeadPoseSmoother {
    rotation: QuatFilter,
    translation: Vec3Filter,
}

impl Default for HeadPoseSmoother {
    fn default() -> Self {
        const MIN_CUTOFF: f64 = 1.0;
        const BETA: f64 = 2.0;
        const DERIVATIVE_CUTOFF: f64 = 1.0;

        Self {
            rotation: QuatFilter::new(MIN_CUTOFF, BETA, DERIVATIVE_CUTOFF),
            translation: Vec3Filter::new(MIN_CUTOFF, BETA, DERIVATIVE_CUTOFF),
        }
    }
}

impl HeadPoseSmoother {
    /// Filters a pose captured at `time`, in seconds.
    pub(crate) fn smooth(&mut self, pose: HeadPose, time: f64) -> HeadPose {
        // The angles are applied in Z (roll), Y (yaw), X (pitch) order.
        let rotation = DQuat::from_euler(
            EulerRot::ZYX,
            pose.roll.to_radians(),
            pose.yaw.to_radians(),
            pose.pitch.to_radians(),
        );
        let [x, y, z, w] = self.rotation.filter(rotation.to_array(), time);
        let (roll, yaw, pitch) = DQuat::from_xyzw(x, y, z, w).to_euler(EulerRot::ZYX);

        HeadPose {
            yaw: yaw.to_degrees(),
            pitch: pitch.to_degrees(),
            roll: roll.to_degrees(),
            translation: pose
                .translation
                .map(|translation| self.translation.filter(translation, time)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} != {b}");
    }

    #[test]
    fn a_still_pose_is_unchanged() {
        let pose = HeadPose {
            yaw: 30.0,
            pitch: -20.0,
            roll: 10.0,
            translation: Some([0.1, -0.2, 0.6]),
        };

        let mut smoother = HeadPoseSmoother::default();
        for frame in 0..10 {
            let smoothed = smoother.smooth(pose, f64::from(frame) / 30.0);
            assert_close(smoothed.yaw, pose.yaw);
            assert_close(smoothed.pitch, pose.pitch);
            assert_close(smoothed.roll, pose.roll);
            for (a, b) in smoothed
                .translation
                .unwrap()
                .into_iter()
                .zip([0.1, -0.2, 0.6])
            {
                assert_close(a, b);
            }
        }
    }

    #[test]
    fn a_jump_is_smoothed() {
        let still = HeadPose {
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            translation: None,
        };

        let mut smoother = HeadPoseSmoother::default();
        smoother.smooth(still, 0.0);
        let smoothed = smoother.smooth(HeadPose { yaw: 40.0, ..still }, 1.0 / 30.0);

        assert!(
            smoothed.yaw > 0.0 && smoothed.yaw < 40.0,
            "{}",
            smoothed.yaw
        );
        assert!(smoothed.translation.is_none());
    }
}

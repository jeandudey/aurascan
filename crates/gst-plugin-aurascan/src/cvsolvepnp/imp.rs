use std::sync::{LazyLock, Mutex};

use gst::glib;
use gst::prelude::*;
use gst::subclass::prelude::*;
use gst_base::subclass::prelude::BaseTransformImpl;

use opencv::core::{CV_64F, Point2f, Vector};
use opencv::geometry;
use opencv::prelude::*;

use eyre::Context;

static CAT: LazyLock<gst::DebugCategory> = LazyLock::new(|| {
    gst::DebugCategory::new(
        "cvsolvepnp",
        gst::DebugColorFlags::empty(),
        Some("SolvePnP Element"),
    )
});

/// Default height of a face detection box, in meters: roughly from the hairline to the chin.
const DEFAULT_FACE_HEIGHT: f64 = 0.19;

#[derive(Debug)]
pub struct SolvePnp {
    intrinsics: Mutex<Intrinsics>,
    face_height: Mutex<f64>,
}

impl Default for SolvePnp {
    fn default() -> Self {
        Self {
            intrinsics: Default::default(),
            face_height: Mutex::new(DEFAULT_FACE_HEIGHT),
        }
    }
}

impl SolvePnp {
    /// Estimates the position of the selected face from the size of its detection box, for models
    /// without keypoints.
    fn estimate_from_face_box(&self, buf: &mut gst::BufferRef) {
        let face = {
            let Ok(meta) = gst::meta::CustomMeta::from_buffer(buf, "SelectedFaceMeta") else {
                return;
            };
            let structure = meta.structure();
            let field = |name| structure.get::<i32>(name).map(f64::from);

            match (field("x"), field("y"), field("w"), field("h")) {
                (Ok(x), Ok(y), Ok(w), Ok(h)) => [x, y, w, h],
                _ => {
                    gst::error!(CAT, imp = self, "Failed to parse SelectedFaceMeta");
                    return;
                }
            }
        };

        let face_height = *self.face_height.lock().unwrap();
        let translation = self
            .intrinsics
            .lock()
            .unwrap()
            .translation_from_face_box(face, face_height);
        let Some([x, y, z]) = translation else {
            gst::warning!(
                CAT,
                imp = self,
                "Can't estimate the position, are the camera intrinsics configured?"
            );
            return;
        };

        gst::debug!(CAT, imp = self, "x={x:.3} y={y:.3} z={z:.3}");

        let Ok(mut meta) = gst::meta::CustomMeta::add(buf, "PnpResultMeta") else {
            gst::error!(CAT, imp = self, "Failed to add PnpResultMeta");
            return;
        };
        let structure = meta.mut_structure();
        structure.set("x", x);
        structure.set("y", y);
        structure.set("z", z);
    }

    fn solve(
        &self,
        object_points: &Mat,
        image_points: &Vector<Point2f>,
        flags: i32,
    ) -> eyre::Result<(Mat, Mat)> {
        let intrinsics = self.intrinsics.lock().unwrap();
        if !intrinsics.is_configured() {
            eyre::bail!("No camera intrinsics configured");
        }

        let camera_matrix = intrinsics
            .camera_matrix()
            .wrap_err("Failed to construct camera matrix")?;

        let dist_coeffs = &intrinsics
            .dist_coeffs()
            .wrap_err("Failed to construct distortion coefficients matrix")?;

        let mut rvec = Mat::default();
        let mut tvec = Mat::default();

        let ok = geometry::solve_pnp(
            object_points,
            image_points,
            &camera_matrix,
            &dist_coeffs,
            &mut rvec,
            &mut tvec,
            // TODO: No initial guess supported, I guess this could improve accuracy
            // by giving an initial rotation from inference results.
            false,
            flags,
        )
        .wrap_err("Failed to run solve_pnp")?;
        if !ok {
            eyre::bail!("solve_pnp returned false");
        }

        Ok((tvec, rvec))
    }
}

#[glib::object_subclass]
impl ObjectSubclass for SolvePnp {
    const NAME: &'static str = "GstAscSolvePnp";
    type Type = super::CvSolvePnp;
    type ParentType = gst_base::BaseTransform;
}

impl ObjectImpl for SolvePnp {
    fn properties() -> &'static [glib::ParamSpec] {
        static PROPERTIES: LazyLock<Vec<glib::ParamSpec>> = LazyLock::new(|| {
            vec![
                glib::ParamSpecDouble::builder("fx")
                    .nick("Focal Point X")
                    .blurb("The x coordinate of the focal point, in pixels")
                    .default_value(0.0)
                    .mutable_playing()
                    .build(),
                glib::ParamSpecDouble::builder("fy")
                    .nick("Focal Point Y")
                    .blurb("The y coordinate of the focal point, in pixels")
                    .default_value(0.0)
                    .mutable_playing()
                    .build(),
                glib::ParamSpecDouble::builder("cx")
                    .nick("Center Point X")
                    .blurb("The x coordinate of the center point, in pixels")
                    .default_value(0.0)
                    .mutable_playing()
                    .build(),
                glib::ParamSpecDouble::builder("cy")
                    .nick("Center Point Y")
                    .blurb("The y coordinate of the center point, in pixels")
                    .default_value(0.0)
                    .mutable_playing()
                    .build(),
                glib::ParamSpecDouble::builder("face-height")
                    .nick("Face Height")
                    .blurb(
                        "Height of a face detection box in meters, used to estimate the position \
                         without keypoints",
                    )
                    .minimum(0.01)
                    .default_value(DEFAULT_FACE_HEIGHT)
                    .mutable_playing()
                    .build(),
            ]
        });

        &PROPERTIES
    }

    fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
        match pspec.name() {
            "fx" => {
                self.intrinsics.lock().unwrap().fx = value.get().unwrap();
            }
            "fy" => {
                self.intrinsics.lock().unwrap().fy = value.get().unwrap();
            }
            "cx" => {
                self.intrinsics.lock().unwrap().cx = value.get().unwrap();
            }
            "cy" => {
                self.intrinsics.lock().unwrap().cy = value.get().unwrap();
            }
            "face-height" => {
                *self.face_height.lock().unwrap() = value.get().unwrap();
            }
            _ => unimplemented!(),
        }
    }

    fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
        match pspec.name() {
            "fx" => self.intrinsics.lock().unwrap().fx.to_value(),
            "fy" => self.intrinsics.lock().unwrap().fy.to_value(),
            "cx" => self.intrinsics.lock().unwrap().cx.to_value(),
            "cy" => self.intrinsics.lock().unwrap().cy.to_value(),
            "face-height" => self.face_height.lock().unwrap().to_value(),
            _ => unimplemented!(),
        }
    }
}

impl GstObjectImpl for SolvePnp {}

impl ElementImpl for SolvePnp {
    fn metadata() -> Option<&'static gst::subclass::ElementMetadata> {
        static METADATA: LazyLock<gst::subclass::ElementMetadata> = LazyLock::new(|| {
            gst::subclass::ElementMetadata::new(
                "OpenCV SolvePnP",
                "Filter/Effect/Video",
                "Finds an object pose from 3D-2D point correspondences using OpenCV's solvePnP",
                "Jean-Pierre De Jesus DIAZ <me@jeandudey.tech>",
            )
        });

        Some(&*METADATA)
    }

    fn pad_templates() -> &'static [gst::PadTemplate] {
        static PAD_TEMPLATES: LazyLock<Vec<gst::PadTemplate>> = LazyLock::new(|| {
            let caps = gst_video::VideoCapsBuilder::new().build();

            let sink_pad_template = gst::PadTemplate::new(
                "sink",
                gst::PadDirection::Sink,
                gst::PadPresence::Always,
                &caps,
            )
            .unwrap();

            let src_pad_template = gst::PadTemplate::new(
                "src",
                gst::PadDirection::Src,
                gst::PadPresence::Always,
                &caps,
            )
            .unwrap();

            vec![sink_pad_template, src_pad_template]
        });

        PAD_TEMPLATES.as_ref()
    }
}

impl BaseTransformImpl for SolvePnp {
    const MODE: gst_base::subclass::BaseTransformMode =
        gst_base::subclass::BaseTransformMode::AlwaysInPlace;
    const PASSTHROUGH_ON_SAME_CAPS: bool = false;
    const TRANSFORM_IP_ON_PASSTHROUGH: bool = true;

    fn transform_ip(&self, buf: &mut gst::BufferRef) -> Result<gst::FlowSuccess, gst::FlowError> {
        gst::debug!(CAT, imp = self, "SolvePnp::transform_ip");

        // Without keypoints there is no PnP problem to solve.
        let Ok(meta) = gst::meta::CustomMeta::from_buffer(buf, "PnpProblemMeta") else {
            self.estimate_from_face_box(buf);
            return Ok(gst::FlowSuccess::Ok);
        };

        let Ok(problem) = PnpProblemMeta::try_from(meta).inspect_err(|err| {
            gst::error!(CAT, imp = self, "Failed to parse PnpProblemMeta: {err}");
        }) else {
            return Ok(gst::FlowSuccess::Ok);
        };

        // TODO: Flags.
        if let Err(err) = self.solve(&problem.object_points, &problem.image_points, 0) {
            gst::error!(CAT, imp = self, "Failed to solve PNP: {err}");
        }

        Ok(gst::FlowSuccess::Ok)
    }
}

#[derive(Debug, Default)]
struct Intrinsics {
    /// Focal length x, in pixels.
    pub fx: f64,
    /// Focal length y, in pixels.
    pub fy: f64,
    /// Principal point x, in pixels.
    pub cx: f64,
    /// Principal point y, in pixels.
    pub cy: f64,
    /// Distortion coefficients.
    ///
    /// There is not a way to configure this yet.
    pub dist_coeffs: Vec<f64>,
}

impl Intrinsics {
    pub fn is_configured(&self) -> bool {
        self.fx > 0.0 && self.fy > 0.0 && self.cx > 0.0 && self.cy > 0.0 && self.dist_coeffs_valid()
    }

    pub fn dist_coeffs_valid(&self) -> bool {
        matches!(self.dist_coeffs.len(), 0 | 4 | 5 | 8 | 12 | 14)
    }

    /// Position of a face from its `[x, y, width, height]` box, in meters and in camera
    /// coordinates: x to the right, y down and z away from the camera.
    pub fn translation_from_face_box(
        &self,
        [x, y, width, height]: [f64; 4],
        face_height: f64,
    ) -> Option<[f64; 3]> {
        if !self.is_configured() || width <= 0.0 || height <= 0.0 {
            return None;
        }

        // The height is used since turning the head sideways changes the width much more.
        let tz = self.fy * face_height / height;
        let tx = (x + width / 2.0 - self.cx) * tz / self.fx;
        let ty = (y + height / 2.0 - self.cy) * tz / self.fy;

        Some([tx, ty, tz])
    }

    pub fn camera_matrix(&self) -> opencv::Result<Mat> {
        Mat::from_slice_2d(&[
            [self.fx, 0.0, self.cx],
            [0.0, self.fy, self.cy],
            [0.0, 0.0, 1.0],
        ])
    }

    pub fn dist_coeffs(&self) -> opencv::Result<Mat> {
        if self.dist_coeffs.is_empty() {
            Mat::zeros(4, 1, CV_64F).and_then(|m| m.to_mat())
        } else {
            Mat::from_slice(&self.dist_coeffs).and_then(|m| m.try_clone())
        }
    }
}

#[derive(Debug)]
pub struct PnpProblemMeta {
    pub id: u32,
    /// An Nx3 matrix, one 3D point per row.
    pub object_points: Mat,
    pub image_points: Vector<Point2f>,
}

impl TryFrom<gst::MetaRef<'_, gst::meta::CustomMeta>> for PnpProblemMeta {
    type Error = eyre::Report;

    fn try_from(meta: gst::MetaRef<'_, gst::meta::CustomMeta>) -> Result<Self, Self::Error> {
        if !meta.has_name("PnpProblemMeta") {
            eyre::bail!("Not a PnpProblemMeta");
        }

        let structure = meta.structure();

        let id: u32 = structure
            .get("id")
            .wrap_err("Failed to get ID from PnpProblemMeta")?;

        Ok(Self {
            id,
            object_points: Mat::default(),
            image_points: Vector::default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn intrinsics() -> Intrinsics {
        Intrinsics {
            fx: 500.0,
            fy: 500.0,
            cx: 320.0,
            cy: 320.0,
            dist_coeffs: Vec::new(),
        }
    }

    #[test]
    fn centered_face_is_on_the_optical_axis() {
        let [x, y, z] = intrinsics()
            .translation_from_face_box([270.0, 270.0, 100.0, 100.0], 0.2)
            .unwrap();
        assert_eq!((x, y, z), (0.0, 0.0, 1.0));
    }

    #[test]
    fn smaller_face_is_further_and_offsets_scale_with_depth() {
        // The center of the box is 100 pixels to the right and 50 above the center.
        let [x, y, z] = intrinsics()
            .translation_from_face_box([395.0, 245.0, 50.0, 50.0], 0.2)
            .unwrap();
        assert_eq!(z, 2.0);
        assert!((x - 0.4).abs() < 1e-12);
        assert!((y + 0.2).abs() < 1e-12);
    }

    #[test]
    fn needs_intrinsics_and_a_non_empty_box() {
        let face = [0.0, 0.0, 10.0, 10.0];
        assert!(
            Intrinsics::default()
                .translation_from_face_box(face, 0.2)
                .is_none()
        );
        assert!(
            intrinsics()
                .translation_from_face_box([0.0, 0.0, 10.0, 0.0], 0.2)
                .is_none()
        );
    }
}

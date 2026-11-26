// SPDX-FileCopyrightText: 2026 Jean-Pierre De Jesus DIAZ <me@jeandudey.tech>
// SPDX-License-Identifier: GPL-3.0-or-later

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

mod imp {
    use std::cell::{OnceCell, RefCell};

    use aurascan_headposeview::Renderer;

    use crate::WGPUArea;

    use super::*;

    /// The head of the scene has a radius of one unit, about 10 cm.
    const UNITS_PER_METER: f64 = 10.0;

    #[derive(Default)]
    pub struct HeadPoseView {
        renderer: OnceCell<Renderer>,
        rotation: RefCell<(f32, f32, f32)>,
        /// Offset from the origin, in scene units.
        offset: RefCell<[f32; 3]>,
        /// First position received, shown at the center of the scene.
        origin: RefCell<Option<[f64; 3]>>,
        aspect_ratio: RefCell<f32>,
        wgpu_area: WGPUArea,
    }

    impl HeadPoseView {
        pub fn set_pose(&self, pose: &crate::HeadPose) {
            *self.rotation.borrow_mut() = (pose.yaw as f32, pose.pitch as f32, pose.roll as f32);

            if let Some(translation) = pose.translation {
                let origin = *self.origin.borrow_mut().get_or_insert(translation);
                // The view mirrors the user, and the camera's y points down and its z away from
                // the camera, so every axis is inverted.
                *self.offset.borrow_mut() = std::array::from_fn(|i| {
                    ((origin[i] - translation[i]) * UNITS_PER_METER) as f32
                });
            }

            self.wgpu_area.queue_render();
        }

        pub fn reset_origin(&self) {
            self.origin.replace(None);
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HeadPoseView {
        const NAME: &'static str = "AscHeadPoseView";
        type Type = super::HeadPoseView;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for HeadPoseView {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            self.wgpu_area.set_auto_render(false);

            self.wgpu_area.connect_resize(glib::clone!(
                #[weak]
                obj,
                move |_wgpu_area, width, height| {
                    *obj.imp().aspect_ratio.borrow_mut() = width as f32 / height as f32;
                }
            ));

            self.wgpu_area.connect_render_wgpu(glib::clone!(
                #[weak]
                obj,
                move |wgpu_area| {
                    let renderer = obj.imp().renderer.get_or_init(|| {
                        Renderer::new(
                            &wgpu_area.device().unwrap(),
                            wgpu_area.color_view().unwrap().texture().format(),
                            wgpu_area.depth_view().unwrap().texture().format(),
                        )
                    });

                    let (yaw, pitch, roll) = *obj.imp().rotation.borrow();
                    renderer.render(
                        &wgpu_area.device().unwrap(),
                        &wgpu_area.queue().unwrap(),
                        &wgpu_area.color_view().unwrap(),
                        &wgpu_area.depth_view().unwrap(),
                        yaw,
                        pitch,
                        roll,
                        *obj.imp().offset.borrow(),
                        *obj.imp().aspect_ratio.borrow(),
                    );
                }
            ));

            self.wgpu_area.set_parent(&*obj);
        }

        fn dispose(&self) {
            self.wgpu_area.unparent();
        }
    }

    impl WidgetImpl for HeadPoseView {}
}

glib::wrapper! {
    pub struct HeadPoseView(ObjectSubclass<imp::HeadPoseView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for HeadPoseView {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl HeadPoseView {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_pose(&self, pose: &crate::HeadPose) {
        self.imp().set_pose(pose);
    }

    /// Centers the head on the next position received.
    pub fn reset_origin(&self) {
        self.imp().reset_origin();
    }
}

// SPDX-FileCopyrightText: 2026 Jean-Pierre De Jesus DIAZ <me@jeandudey.tech>
// SPDX-License-Identifier: GPL-3.0-or-later

use std::sync::{Arc, Mutex};

use gst::prelude::*;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib};

use crate::head_pose::{HeadPose, HeadPoseSmoother};

/// Width and height of the input of the face detector.
const DETECTOR_SIZE: i32 = 640;

/// Assumed horizontal field of view of the camera, used to estimate the position of the head until
/// cameras can be calibrated.
const CAMERA_HORIZONTAL_FOV_DEGREES: f64 = 60.0;

#[derive(Default, Debug, Clone, Copy, PartialEq, glib::Enum)]
#[enum_type(name = "AscViewfinderState")]
pub enum ViewfinderState {
    #[default]
    Loading,
    Ready,
    NoCameras,
    Error,
}

#[derive(Debug)]
enum StateChangeState {
    Equal,
    Differ,
    Error,
    NotDone,
}

mod imp {
    use std::cell::{Cell, OnceCell, RefCell};
    use std::marker::PhantomData;
    use std::sync::LazyLock;

    use glib::Properties;

    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::Viewfinder)]
    pub struct Viewfinder {
        #[property(get, explicit_notify, default)]
        state: Cell<ViewfinderState>,
        #[property(get = Self::detect_head_pose, set = Self::set_detect_head_pose, explicit_notify)]
        detect_head_pose: PhantomData<bool>,
        #[property(get, set = Self::set_backend, explicit_notify, builder(gstaurascan::BackendType::default()))]
        backend: Cell<gstaurascan::BackendType>,
        #[property(get, set = Self::set_camera, nullable, explicit_notify)]
        camera: RefCell<Option<crate::Camera>>,
        #[property(get, set, construct_only)]
        application_id: RefCell<glib::GString>,

        pub camerabin: OnceCell<gst::Element>,
        pub camera_element: OnceCell<gst::Element>,
        pub capsfilter: OnceCell<gst::Element>,
        pub inference_branch: RefCell<Option<gst::Element>>,

        pub devices: OnceCell<crate::DeviceProvider>,
        pub bus_watch: OnceCell<gst::bus::BusWatchGuard>,
        pub tee: OnceCell<crate::PipelineTee>,

        picture: gtk::Picture,
        offload: gtk::GraphicsOffload,
    }

    impl Viewfinder {
        pub fn camerabin(&self) -> &gst::Element {
            self.camerabin.get().unwrap()
        }

        pub fn set_state(&self, state: ViewfinderState) {
            if state != self.state.replace(state) {
                self.obj().notify_state();
            }
        }

        fn detect_head_pose(&self) -> bool {
            self.inference_branch.borrow().is_some()
        }

        fn set_detect_head_pose(&self, detect: bool) {
            if detect == self.detect_head_pose() {
                return;
            }

            let tee = self.tee.get().unwrap();
            if detect {
                match self.obj().create_inference_bin() {
                    Ok(inference_branch) => {
                        tee.add_branch(&inference_branch);
                        self.inference_branch.replace(Some(inference_branch));
                    }
                    Err(e) => {
                        log::error!("Failed to create inference branch: {}", e);
                        return;
                    }
                }
            } else if let Some(inference_branch) = self.inference_branch.take() {
                tee.remove_branch(&inference_branch);
            }

            log::debug!("Notifying detect change");
            self.obj().notify_detect_head_pose();
        }

        fn set_backend(&self, backend: gstaurascan::BackendType) {
            if backend == self.backend.get() {
                return;
            }

            if self.inference_branch.borrow().is_some() {
                log::warn!("Backend change is not supported when inference branch is active");
                return;
            }

            self.backend.replace(backend);
            self.obj().notify_backend();
        }

        fn set_camera(&self, camera: Option<crate::Camera>) {
            let obj = self.obj();

            if !matches!(obj.state(), ViewfinderState::Ready | ViewfinderState::Error) {
                log::error!("Could not set camera, the viewfinder is not ready");
                return;
            }

            if camera == self.camera.replace(camera.clone()) {
                return;
            }

            if matches!(obj.state(), ViewfinderState::Error) {
                if self
                    .devices
                    .get()
                    .and_then(|devices| devices.camera(0))
                    .is_some()
                {
                    self.set_state(ViewfinderState::Ready);
                } else {
                    self.set_state(ViewfinderState::NoCameras);
                }
            }

            if obj.is_realized()
                && matches!(
                    self.camerabin().current_state(),
                    gst::State::Playing | gst::State::Paused
                )
            {
                obj.stop_stream();
            }

            if let Some(camera) = camera
                && let Err(err) = obj.setup_camera_element(&camera)
            {
                log::error!("Could not reconfigure camera element: {err}");
                self.set_state(ViewfinderState::Error);
            }

            if obj.is_realized() && matches!(obj.state(), ViewfinderState::Ready) {
                obj.start_stream();
            }

            obj.notify_camera();
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Viewfinder {
        const NAME: &'static str = "AscViewfinder";
        type Type = super::Viewfinder;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for Viewfinder {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            let camerabin = gst::ElementFactory::make("camerabin")
                .property("location", None::<&str>)
                .build()
                .expect("Missing GStreamer Bad Plug-ins");
            self.camerabin.set(camerabin).unwrap();

            let bus = self.camerabin().bus().unwrap();
            let watch = bus
                .add_watch_local(glib::clone!(
                    #[weak]
                    obj,
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move |_, msg| {
                        obj.on_bus_message(msg);
                        glib::ControlFlow::Continue
                    }
                ))
                .unwrap();
            self.bus_watch.set(watch).unwrap();

            let tee = crate::PipelineTee::new();

            let paintablesink = gst::ElementFactory::make("gtk4paintablesink")
                .property("sync", false)
                .build()
                .expect("Missing gst-plugin-gtk4");

            let paintable = paintablesink.property::<gdk::Paintable>("paintable");

            let is_yuv_natively_supported = {
                let yuv_caps =
                    gst_video::video_make_raw_caps(&[gst_video::VideoFormat::Yuy2]).build();
                !paintablesink
                    .pad_template("sink")
                    .unwrap()
                    .caps()
                    .intersect(&yuv_caps)
                    .is_empty()
            };
            let sink = if is_yuv_natively_supported {
                let bin = gst::Bin::default();

                bin.add(&paintablesink).unwrap();
                bin.add_pad(
                    &gst::GhostPad::with_target(&paintablesink.static_pad("sink").unwrap())
                        .unwrap(),
                )
                .unwrap();

                bin.upcast()
            } else {
                let is_gl_supported = paintable
                    .property::<Option<gdk::GLContext>>("gl-context")
                    .is_some();
                if is_gl_supported {
                    gst::ElementFactory::make("glsinkbin")
                        .property("sync", false)
                        .property("sink", &paintablesink)
                        .build()
                        .expect("Missing GStreamer Base Plug-ins")
                } else {
                    let bin = gst::Bin::default();
                    let convert = gst::ElementFactory::make("videoconvert")
                        .build()
                        .expect("Missing GStreamer Base Plug-ins");
                    bin.add(&convert).unwrap();
                    bin.add(&paintablesink).unwrap();
                    convert.link(&paintablesink).unwrap();

                    bin.add_pad(
                        &gst::GhostPad::with_target(&convert.static_pad("sink").unwrap()).unwrap(),
                    )
                    .unwrap();

                    bin.upcast()
                }
            };

            tee.add_branch(&sink);
            self.camerabin().set_property("viewfinder-sink", &tee);

            self.tee.set(tee).unwrap();

            self.picture
                .set_accessible_role(gtk::AccessibleRole::Presentation);
            self.picture.set_hexpand(true);
            self.picture.set_vexpand(true);
            self.picture.set_paintable(Some(&paintable));

            self.offload.set_child(Some(&self.picture));
            self.offload.set_parent(&*obj);
            self.offload.set_black_background(true);

            let devices = crate::DeviceProvider::instance();
            self.devices.set(devices.clone()).unwrap();

            if devices.started() {
                obj.init();
            } else {
                devices.connect_started_notify(glib::clone!(
                    #[weak]
                    obj,
                    move |_| {
                        obj.init();
                    }
                ));
            }
        }

        fn dispose(&self) {
            if let Err(err) = self.camerabin().set_state(gst::State::Null) {
                log::error!("Could not stop camerabin: {:?}", err);
            }

            self.offload.unparent();
        }

        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: LazyLock<Vec<glib::subclass::Signal>> = LazyLock::new(|| {
                vec![
                    glib::subclass::Signal::builder("fps-measurements")
                        .param_types([f64::static_type(), f64::static_type(), f64::static_type()])
                        .build(),
                    glib::subclass::Signal::builder("head-pose")
                        .param_types([HeadPose::static_type()])
                        .build(),
                ]
            });

            &SIGNALS
        }
    }

    impl WidgetImpl for Viewfinder {
        fn realize(&self) {
            self.parent_realize();

            log::debug!("Viewfinder state: {:?}", self.obj().state());

            if matches!(self.obj().state(), ViewfinderState::Ready) {
                log::debug!("Viewfinder realized: starting stream");
                self.obj().start_stream();
            }
        }

        fn unrealize(&self) {
            log::debug!("Viewfinder unrealized: stopping stream");
            self.obj().stop_stream();

            self.parent_unrealize();
        }
    }
}

glib::wrapper! {
    pub struct Viewfinder(ObjectSubclass<imp::Viewfinder>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Viewfinder {
    pub fn new(application_id: impl glib::IntoGStr) -> Self {
        application_id.run_with_gstr(|application_id| {
            glib::Object::builder()
                .property("application-id", application_id)
                .build()
        })
    }

    pub fn start_stream(&self) {
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                obj.change_status_inner(gst::State::Playing).await;
            }
        ));
    }

    async fn change_status_inner(&self, state: gst::State) {
        let (sender, receiver) = futures_channel::oneshot::channel();
        let camerabin = self.imp().camerabin();
        std::thread::spawn(glib::clone!(
            #[weak]
            camerabin,
            move || {
                let timeout = gst::format::ClockTime::from_seconds(2);
                let (res, current_state, pending_state) = camerabin.state(Some(timeout));
                let new_state_is = match res {
                    Ok(change_done) => {
                        if change_done == gst::StateChangeSuccess::Async {
                            camerabin.set_locked_state(true);
                            log::debug!(
                                "Camerabin could not change state from {current_state:?} to {pending_state:?}"
                            );
                            StateChangeState::NotDone
                        } else if current_state == state {
                            StateChangeState::Equal
                        } else {
                            StateChangeState::Differ
                        }
                    }
                    Err(err) => {
                        log::error!("Previous camerabin state change failed: {err}");
                        StateChangeState::Error
                    }
                };
                sender.send(new_state_is).unwrap();
            }
        )).join().unwrap();

        let change_state = receiver.await.unwrap();
        match change_state {
            StateChangeState::Equal => (),
            StateChangeState::NotDone => {
                log::debug!("Aborting camerabin state change {state:?}");
                camerabin.abort_state();
                camerabin.set_locked_state(false);
                self.set_camerabin_state(state);
            }
            StateChangeState::Error | StateChangeState::Differ => self.set_camerabin_state(state),
        }
    }

    fn set_camerabin_state(&self, state: gst::State) {
        match self.imp().camerabin().set_state(state) {
            Err(err) => {
                log::error!("Could not start camerabin: {err}");
                self.imp().set_state(ViewfinderState::Error);
            }
            Ok(gst::StateChangeSuccess::Async) => {
                log::debug!("Trying to set camerabin state to {state:?}");
            }
            Ok(_) => {
                log::debug!("Camerabin successfully state set to {state:?}");
            }
        }
    }

    pub fn stop_stream(&self) {
        if let Err(err) = self.imp().camerabin().set_state(gst::State::Null) {
            log::error!("Could not pause camerabin: {err}");
            self.imp().set_state(ViewfinderState::Error);
        } else {
            log::debug!("Camerabin state successfully set to NULL");
        }
    }

    pub fn connect_fps_measurements<F>(&self, f: F) -> glib::SignalHandlerId
    where
        F: Fn(&Self, f64, f64, f64) + 'static,
    {
        self.connect_closure(
            "fps-measurements",
            false,
            glib::closure_local!(|obj, fps, droprate, avgfps| f(obj, fps, droprate, avgfps)),
        )
    }

    fn create_camera_element(
        &self,
        device_src: &gst::Element,
    ) -> Result<gst::Element, glib::BoolError> {
        let bin = gst::Bin::new();

        let capsfilter = gst::ElementFactory::make("capsfilter").build()?;
        let decodebin3 = gst::ElementFactory::make("decodebin3").build()?;
        let capsfilter_post_decode = gst::ElementFactory::make("capsfilter").build()?;
        let caps_post_decode = gst::Caps::builder("video/x-raw").build();
        capsfilter_post_decode.set_property("caps", &caps_post_decode);

        bin.add_many(&[
            device_src,
            &capsfilter,
            &decodebin3,
            &capsfilter_post_decode,
        ])?;
        gst::Element::link_many([device_src, &capsfilter, &decodebin3])?;

        self.imp().capsfilter.set(capsfilter).unwrap();

        let (sender, receiver) = futures_channel::oneshot::channel();
        let sender = Arc::new(Mutex::new(Some(sender)));
        decodebin3.connect_pad_added(glib::clone!(
            #[weak]
            capsfilter_post_decode,
            move |_, pad| {
                let has_succeeded = pad.link(&capsfilter_post_decode.static_pad("sink").unwrap()).inspect_err(|err| {
                    log::error!("Failed to link decodebin3:video_%u pad with capsfilter_post_decode:sink pad: {err}");
                }).is_ok();
                let mut guard = sender.lock().unwrap();
                if let Some(sender) = guard.take() {
                    sender.send(has_succeeded).ok();
                }
            }
        ));

        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let has_succeeded = receiver.await.unwrap_or(false);
                if !has_succeeded {
                    obj.imp().set_state(ViewfinderState::Error);
                }
            }
        ));

        let pad = capsfilter_post_decode.static_pad("src").unwrap();
        let ghost_pad = gst::GhostPad::with_target(&pad)?;
        ghost_pad.set_active(true)?;

        bin.add_pad(&ghost_pad)?;

        let wrappercamerabinsrc = gst::ElementFactory::make("wrappercamerabinsrc")
            .property("video-source", &bin)
            .build()
            .expect("Missing GStreamer Bad Plug-ins");

        Ok(wrappercamerabinsrc)
    }

    fn setup_camera_element(&self, camera: &crate::Camera) -> Result<(), glib::BoolError> {
        let imp = self.imp();

        if let Some(element) = imp.camera_element.get() {
            camera.reconfigure(element)?;
        } else {
            let element = camera.create_element(&self.application_id())?;

            let wrapper = self.create_camera_element(&element)?;
            imp.camerabin().set_property("camera-source", &wrapper);

            imp.camera_element.set(element).unwrap();
        }

        if let Some(capsfilter) = imp.capsfilter.get() {
            let caps = camera.best_caps();
            capsfilter.set_property("caps", &caps);
        }

        Ok(())
    }

    fn create_inference_bin(&self) -> Result<gst::Element, glib::BoolError> {
        log::debug!("Creating inference bin for backend {:?}", self.backend());

        let bin = gst::Bin::new();

        let videoconvertscale = gst::ElementFactory::make("videoconvertscale")
            .property("add-borders", true)
            .build()?;

        // The models take float input. A string, the bindings only know this format from
        // GStreamer 1.30.
        let caps = gst::Caps::builder("video/x-raw")
            .field("format", "RGBP_F32LE")
            .field("width", DETECTOR_SIZE)
            .field("height", DETECTOR_SIZE)
            .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
            .build();

        let capsfilter = gst::ElementFactory::make("capsfilter")
            .property("caps", &caps)
            .build()?;

        if self.backend() != gstaurascan::BackendType::Flex {
            log::warn!(
                "Backend {:?} is not available with ONNX Runtime, using the CPU",
                self.backend()
            );
        }

        // ONNX Runtime's default makes the thread pools of both models fight each other, which is
        // several times slower.
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
        let detector_threads = (cpus / 4).clamp(1, 4) as i32;
        let head_pose_threads = (cpus / 2).clamp(1, 8) as i32;

        let scrfdinference = gst::ElementFactory::make("onnxinference")
            .property_from_str("execution-provider", "cpu")
            .property_from_str("optimization-level", "enable-all")
            .property("model-file", crate::model_path("scrfd_500m.onnx"))
            .property("intra-op-threads", detector_threads)
            .build()?;

        let scrfdtensordec = gst::ElementFactory::make("scrfdtensordec").build()?;

        let bytetracker = gst::ElementFactory::make("bytetracker").build()?;

        let faceselector = gst::ElementFactory::make("faceselector").build()?;

        let videocropscale = gst::ElementFactory::make("videocropscale").build()?;

        // Not a video caps builder, it would restrict the format.
        let crop_caps = gst::Caps::builder("video/x-raw")
            .field("width", 224)
            .field("height", 224)
            .build();

        let cropcapsfilter = gst::ElementFactory::make("capsfilter")
            .property("caps", &crop_caps)
            .build()?;

        let sixdrepnet360inference = gst::ElementFactory::make("onnxinference")
            .property_from_str("execution-provider", "cpu")
            .property_from_str("optimization-level", "enable-all")
            .property("model-file", crate::model_path("sixdrepnet360.onnx"))
            .property("intra-op-threads", head_pose_threads)
            .build()?;

        let sixdrepnet360tensordec = gst::ElementFactory::make("sixdrepnet360tensordec").build()?;

        // Intrinsics of the frame the face is detected in. The camera image is letterboxed into
        // it, so for a landscape camera its width covers the whole field of view.
        let center = f64::from(DETECTOR_SIZE) / 2.0;
        let focal_length = center / (CAMERA_HORIZONTAL_FOV_DEGREES.to_radians() / 2.0).tan();
        let cvsolvepnp = gst::ElementFactory::make("cvsolvepnp")
            .property("fx", focal_length)
            .property("fy", focal_length)
            .property("cx", center)
            .property("cy", center)
            .build()?;

        let (pose_sender, pose_receiver) = async_channel::unbounded::<(HeadPose, f64)>();
        cvsolvepnp.static_pad("src").unwrap().add_probe(
            gst::PadProbeType::BUFFER,
            move |_, info| {
                if let Some(buffer) = info.buffer()
                    && let Some(pose) = HeadPose::from_buffer(buffer)
                    && let Some(pts) = buffer.pts()
                {
                    let time = pts.nseconds() as f64 / 1e9;
                    pose_sender.try_send((pose, time)).ok();
                }

                gst::PadProbeReturn::Ok
            },
        );

        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let mut smoother = HeadPoseSmoother::default();
                while let Ok((pose, time)) = pose_receiver.recv().await {
                    obj.emit_head_pose(smoother.smooth(pose, time));
                }
            }
        ));

        let fakesink = gst::ElementFactory::make("fakesink")
            .property("sync", false)
            .build()?;

        let fpsdisplaysink = gst::ElementFactory::make("fpsdisplaysink")
            .property("text-overlay", false)
            .property("signal-fps-measurements", true)
            .property("video-sink", &fakesink)
            .property("sync", false)
            .build()?;

        let (sender, receiver) = async_channel::unbounded::<(f64, f64, f64)>();
        fpsdisplaysink.connect("fps-measurements", false, move |args| {
            let fps = args[1].get::<f64>().unwrap();
            let droprate = args[2].get::<f64>().unwrap();
            let avgfps = args[3].get::<f64>().unwrap();
            sender.send_blocking((fps, droprate, avgfps)).ok();
            None
        });

        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                while let Ok((fps, droprate, avgfps)) = receiver.recv().await {
                    obj.emit_fps_measurements(fps, droprate, avgfps);
                }
            }
        ));

        bin.add_many([
            &videoconvertscale,
            &capsfilter,
            &scrfdinference,
            &scrfdtensordec,
            &bytetracker,
            &faceselector,
            &videocropscale,
            &cropcapsfilter,
            &sixdrepnet360inference,
            &sixdrepnet360tensordec,
            &cvsolvepnp,
            &fpsdisplaysink,
        ])
        .unwrap();

        gst::Element::link_many([
            &videoconvertscale,
            &capsfilter,
            &scrfdinference,
            &scrfdtensordec,
            &bytetracker,
            &faceselector,
            &videocropscale,
            &cropcapsfilter,
            &sixdrepnet360inference,
            &sixdrepnet360tensordec,
            &cvsolvepnp,
            &fpsdisplaysink,
        ])
        .unwrap();

        let pad = videoconvertscale.static_pad("sink").unwrap();
        let ghost_pad = gst::GhostPad::with_target(&pad).unwrap();
        ghost_pad.set_active(true).unwrap();
        bin.add_pad(&ghost_pad).unwrap();

        Ok(bin.upcast())
    }

    fn init(&self) {
        log::debug!("Viewfinder init");

        let imp = self.imp();
        let devices = imp.devices.get().unwrap();

        if let Some(camera) = devices.default_camera().or_else(|| devices.camera(0))
            && matches!(
                self.state(),
                ViewfinderState::NoCameras | ViewfinderState::Loading | ViewfinderState::Error
            )
        {
            imp.set_state(ViewfinderState::Ready);
            self.set_camera(Some(camera));
        }

        glib::timeout_add_local_once(
            std::time::Duration::from_secs(2),
            glib::clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    if matches!(obj.state(), ViewfinderState::Loading) {
                        obj.imp().set_state(ViewfinderState::NoCameras);
                    }
                }
            ),
        );
    }

    fn on_bus_message(&self, msg: &gst::Message) {
        match msg.view() {
            gst::MessageView::Error(err) => self.on_pipeline_error(err),
            _ => {}
        }
    }

    fn on_pipeline_error(&self, err: &gst::message::Error) {
        log::error!(
            "Bus error from {:?}\n{}\n{:?}",
            err.src().map(|s| s.path_string()),
            err.error(),
            err.debug()
        );

        // A failure of the inference branch only stops the detection.
        let from_inference_branch =
            self.imp()
                .inference_branch
                .borrow()
                .as_ref()
                .is_some_and(|branch| {
                    err.src()
                        .is_some_and(|src| src == branch || src.has_as_ancestor(branch))
                });
        if from_inference_branch {
            self.set_detect_head_pose(false);
            return;
        }

        if self.imp().camerabin().current_state() != gst::State::Playing {
            self.imp().set_state(ViewfinderState::Error);
        }
    }

    pub fn connect_head_pose<F>(&self, f: F) -> glib::SignalHandlerId
    where
        F: Fn(&Self, HeadPose) + 'static,
    {
        self.connect_closure(
            "head-pose",
            false,
            glib::closure_local!(|obj, pose| f(obj, pose)),
        )
    }

    fn emit_head_pose(&self, pose: HeadPose) {
        // Samples can still be queued after the detection stops.
        if self.detect_head_pose() {
            log::trace!("{pose:?}");
            self.emit_by_name::<()>("head-pose", &[&pose]);
        }
    }

    fn emit_fps_measurements(&self, fps: f64, droprate: f64, avgfps: f64) {
        self.emit_by_name::<()>("fps-measurements", &[&fps, &droprate, &avgfps]);
    }
}

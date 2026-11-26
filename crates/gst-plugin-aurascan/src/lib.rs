use gst::glib;

pub mod bytetracker;
//pub mod cvsolvepnp;
pub mod faceselector;
#[cfg(feature = "burn")]
pub mod headposeinferencebin;
pub mod scrfd;
pub mod scrfdtensordec;
#[cfg(feature = "burn")]
pub mod sixdrepnet360;
pub mod sixdrepnet360tensordec;
pub mod videocropscale;

#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, glib::Enum)]
#[repr(C)]
#[enum_type(name = "GstAscBackendType")]
pub enum BackendType {
    #[default]
    Flex = 0,
    Vulkan = 1,
    Rocm = 2,
}

fn plugin_init(plugin: &gst::Plugin) -> Result<(), glib::BoolError> {
    if !gst::meta::CustomMeta::is_registered("EulerAnglesMeta") {
        gst::meta::CustomMeta::register("EulerAnglesMeta", &[]);
    }

    if !gst::meta::CustomMeta::is_registered("SelectedFaceMeta") {
        gst::meta::CustomMeta::register("SelectedFaceMeta", &[]);
    }

    if !gst::meta::CustomMeta::is_registered("HeadPoseMeta") {
        gst::meta::CustomMeta::register("HeadPoseMeta", &[]);
    }

    //if !gst::meta::CustomMeta::is_registered("PnpProblemMeta") {
    //    gst::meta::CustomMeta::register("PnpProblemMeta", &[]);
    //}

    //if !gst::meta::CustomMeta::is_registered("PnpResultMeta") {
    //    gst::meta::CustomMeta::register("PnpResultMeta", &[]);
    //}

    bytetracker::register(plugin)?;
    //cvsolvepnp::register(plugin)?;
    faceselector::register(plugin)?;
    scrfd::register(plugin)?;
    scrfdtensordec::register(plugin)?;
    #[cfg(feature = "burn")]
    sixdrepnet360::register(plugin)?;
    sixdrepnet360tensordec::register(plugin)?;
    videocropscale::register(plugin)?;

    #[cfg(feature = "burn")]
    headposeinferencebin::register(plugin)?;

    Ok(())
}

gst::plugin_define!(
    aurascan,
    env!("CARGO_PKG_DESCRIPTION"),
    plugin_init,
    concat!(env!("CARGO_PKG_VERSION"), "-", env!("COMMIT_ID")),
    "LGPL",
    env!("CARGO_PKG_NAME"),
    env!("CARGO_PKG_NAME"),
    env!("CARGO_PKG_REPOSITORY"),
    env!("BUILD_REL_DATE")
);

//! The modules compiled into OpenPeriph. Shared by the CLI and the service so
//! both always see the same devices.

use openperiph_core::Module;

/// Built-in modules, in discovery order. Vendor modules come first so a
/// device with its own module is listed before the generic battery reader.
// Entries depend on cargo features, so the vec can't be built with `vec![]`.
#[allow(unused_mut, clippy::vec_init_then_push)]
pub fn modules() -> Vec<Box<dyn Module>> {
    let mut v: Vec<Box<dyn Module>> = Vec::new();
    #[cfg(feature = "steelseries")]
    v.push(Box::new(
        openperiph_module_steelseries::SteelSeriesModule::default(),
    ));
    #[cfg(feature = "razer")]
    v.push(Box::new(openperiph_module_razer::RazerModule::default()));
    #[cfg(feature = "logitech-hidpp")]
    v.push(Box::new(
        openperiph_module_logitech_hidpp::HidppModule::default(),
    ));
    #[cfg(feature = "via")]
    v.push(Box::new(openperiph_module_via::ViaModule::default()));
    #[cfg(feature = "ddc")]
    v.push(Box::new(openperiph_module_ddc::DdcModule::default()));
    #[cfg(feature = "hid-battery")]
    v.push(Box::new(
        openperiph_module_hid_battery::HidBatteryModule::default(),
    ));
    v
}

//! The registered drivers, in connect-device precedence order.
use super::*;

/// One registered provider: its key, default address, and erased driver.
/// New providers append one row in [`registered_drivers`].
pub struct RegisteredDriver {
    /// Driver key (`sim`/`xair`/`dl32s`), also the `caps.driver` value.
    pub name: &'static str,
    /// Address used when `connect` omits one.
    pub default_addr: &'static str,
    /// The erased driver.
    pub driver: Arc<dyn DynDriver>,
}

impl RegisteredDriver {
    /// Merged param registry for this provider: the canonical catalogue
    /// plus the driver's contributed [`DynDriver::param_defs`] rows
    /// (canonical ids win on collision, see
    /// [`ParamRegistry::register`](openfader_core::params::ParamRegistry::register)),
    /// then the driver's
    /// [`DynDriver::param_range_overrides`] bounds over the canonical rows
    /// (ranges only, kinds, scopes and defaults are untouched, and every
    /// other provider keeps canonical ranges). The engine builds one per
    /// driver at boot and resolves every caps / poll / snapshot / recall
    /// path through it, so a mixer with unique DSP arrives without editing
    /// core.
    pub fn param_registry(&self) -> ParamRegistry {
        let mut reg = ParamRegistry::canonical();
        reg.register(self.driver.param_defs());
        for (id, lo, hi) in self.driver.param_range_overrides() {
            reg.override_range(id, *lo, *hi);
        }
        reg
    }
}

/// Build the registry in connect-device precedence order (sim first as the
/// fallback, then hardware in the historical if/else priority). The engine
/// holds these in a `HashMap<String, RegisteredDriver>`; the `Vec` order
/// is the device-claim and display order.
pub fn registered_drivers(preset: Option<openfader_sim::SimPreset>) -> Vec<RegisteredDriver> {
    let sim = match preset {
        Some(p) => openfader_sim::SimDriver::with_preset(p),
        None => openfader_sim::SimDriver::new(),
    };
    vec![
        RegisteredDriver {
            name: "sim",
            default_addr: "sim://local",
            driver: Arc::new(sim),
        },
        RegisteredDriver {
            name: "xair",
            default_addr: "192.168.1.1",
            driver: Arc::new(openfader_proto_xair::XAirDriver::new()),
        },
        RegisteredDriver {
            name: "dl32s",
            default_addr: "192.168.1.1",
            driver: Arc::new(openfader_proto_dl32s::Dl32sDriver::new()),
        },
        RegisteredDriver {
            name: "wing",
            default_addr: "192.168.1.1",
            driver: Arc::new(openfader_proto_wing::WingDriver::new()),
        },
        RegisteredDriver {
            name: "x32",
            default_addr: "192.168.1.1",
            driver: Arc::new(openfader_proto_x32::X32Driver::new()),
        },
        RegisteredDriver {
            name: "soundcraft-ui",
            default_addr: "192.168.1.1",
            driver: Arc::new(openfader_proto_soundcraft_ui::SoundcraftUiDriver::new()),
        },
        RegisteredDriver {
            name: "qu",
            default_addr: "192.168.1.1",
            driver: Arc::new(openfader_proto_qu::QuDriver::new()),
        },
        RegisteredDriver {
            name: "yamaha",
            default_addr: "192.168.1.1",
            driver: Arc::new(openfader_proto_yamaha::YamahaDriver::new()),
        },
        RegisteredDriver {
            name: "studiolive",
            default_addr: "192.168.1.1",
            driver: Arc::new(openfader_proto_studiolive::StudioLiveDriver::new()),
        },
        RegisteredDriver {
            name: "sq",
            default_addr: "192.168.1.1",
            driver: Arc::new(openfader_proto_sq::SqDriver::new()),
        },
        RegisteredDriver {
            name: "dlive",
            default_addr: "192.168.1.1",
            driver: Arc::new(openfader_proto_dlive::DliveDriver::default()),
        },
    ]
}

/// Sorted driver keys for `unknown driver` diagnostics.
pub fn driver_names(map: &HashMap<String, RegisteredDriver>) -> Vec<String> {
    let mut names: Vec<String> = map.keys().cloned().collect();
    names.sort();
    names
}

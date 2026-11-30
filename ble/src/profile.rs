//! Which services a device advertises, and what the shell may set up.
//!
//! `defaultSetup` in `src/ble/connectable.js` is the reference. Two properties of
//! that code are load-bearing and encoded here as structure rather than comments:
//!
//! 1. **One control service only.** FTMS wins over FEC, FEC over WCPS. Setting up
//!    two control services makes some trainers fight over resistance, and the only
//!    recovery is a power cycle, so [`SetupPlan::control`] is an `Option<ControlService>`
//!    and [`plan_services`] can never return two.
//! 2. **Heart rate does not end setup.** Commit 1b3d458 made HRS setup fall through
//!    to control and cadence: the Zwift Hub proxies heart rate over a separate HRS
//!    while still offering FTMS, and the Tickr X offers CSC next to HRS. There is no
//!    early return after heart rate here, and a test pins it.

use crate::source::DeviceRole;
use crate::uuids::GattService;

/// Primary services seen after discovery. Filled by the radio, consumed pure.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ServiceProfile {
    pub fitness_machine: bool,
    pub fec: bool,
    pub wahoo_fitness_machine: bool,
    pub cycling_power: bool,
    pub speed_cadence: bool,
    pub heart_rate: bool,
    pub battery: bool,
    pub smo2: bool,
    pub core_temp: bool,
    pub open_bike_control: bool,
    pub race_controller: bool,
}

impl ServiceProfile {
    pub fn from_services(services: impl IntoIterator<Item = GattService>) -> Self {
        let mut profile = Self::default();
        for service in services {
            profile.insert(service);
        }
        profile
    }

    pub fn insert(&mut self, service: GattService) {
        match service {
            GattService::FitnessMachine => self.fitness_machine = true,
            GattService::Fec => self.fec = true,
            GattService::WahooFitnessMachine => self.wahoo_fitness_machine = true,
            GattService::CyclingPower => self.cycling_power = true,
            GattService::SpeedCadence => self.speed_cadence = true,
            GattService::HeartRate => self.heart_rate = true,
            GattService::Battery => self.battery = true,
            GattService::SmO2 => self.smo2 = true,
            GattService::CoreTemp => self.core_temp = true,
            GattService::OpenBikeControl => self.open_bike_control = true,
            GattService::RaceController => self.race_controller = true,
        }
    }
}

/// The single trainer control protocol in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlService {
    /// Bluetooth SIG Fitness Machine Service, the preferred path.
    Ftms,
    /// ANT+ FE-C tunnelled over the Garmin FEC GATT service.
    Fec,
    /// Wahoo's proprietary fitness machine service.
    Wcps,
}

/// A service the shell started, in the order it was started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceKind {
    Battery,
    HeartRate,
    Control(ControlService),
    PowerMeter,
    CadenceSensor,
}

/// Everything setup will start. Data, not control flow: a device either has a
/// plan or it has nothing this crate can drive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SetupPlan {
    pub battery: bool,
    pub heart_rate: bool,
    pub control: Option<ControlService>,
    pub power_meter: bool,
    pub cadence_sensor: bool,
}

impl SetupPlan {
    /// Services in setup order, which is also the order disconnect stops them.
    pub fn services(&self) -> Vec<ServiceKind> {
        let mut started = Vec::new();
        if self.battery {
            started.push(ServiceKind::Battery);
        }
        if self.heart_rate {
            started.push(ServiceKind::HeartRate);
        }
        if let Some(control) = self.control {
            started.push(ServiceKind::Control(control));
        }
        if self.power_meter {
            started.push(ServiceKind::PowerMeter);
        }
        if self.cadence_sensor {
            started.push(ServiceKind::CadenceSensor);
        }
        started
    }

    /// True when the plan can deliver or control power.
    pub fn drives_trainer_or_power(&self) -> bool {
        self.control.is_some() || self.power_meter
    }
}

/// What a device is for, from the services it advertises.
///
/// Service order is the PWA's `connectable.js` setup order, with one deliberate
/// exception: control wins over everything, so a trainer that also proxies heart
/// rate (the Zwift Hub) is still a trainer. A role is never guessed from the name.
pub fn infer_role(profile: &ServiceProfile) -> DeviceRole {
    if select_control(profile).is_some() {
        DeviceRole::Controllable
    } else if profile.cycling_power {
        DeviceRole::PowerMeter
    } else if profile.speed_cadence {
        DeviceRole::SpeedCadence
    } else if profile.heart_rate {
        DeviceRole::HeartRate
    } else if profile.smo2 {
        DeviceRole::SmO2
    } else if profile.core_temp {
        DeviceRole::CoreTemp
    } else if profile.open_bike_control {
        DeviceRole::OpenBikeControl
    } else if profile.race_controller {
        DeviceRole::RaceController
    } else {
        DeviceRole::Generic
    }
}

/// FTMS > FEC > WCPS, and never more than one.
pub fn select_control(profile: &ServiceProfile) -> Option<ControlService> {
    if profile.fitness_machine {
        Some(ControlService::Ftms)
    } else if profile.fec {
        Some(ControlService::Fec)
    } else if profile.wahoo_fitness_machine {
        Some(ControlService::Wcps)
    } else {
        None
    }
}

/// The pure form of `defaultSetup`.
///
/// A controllable device does not also start a separate power meter or cadence
/// sensor: the JS reference returns from the trainer branch, because the trainer's
/// own measurement stream carries power and cadence. Battery setup never returns,
/// and heart rate only stops when there is nothing left to set up.
pub fn plan_services(profile: &ServiceProfile) -> SetupPlan {
    let control = select_control(profile);
    SetupPlan {
        battery: profile.battery,
        heart_rate: profile.heart_rate,
        control,
        power_meter: control.is_none() && profile.cycling_power,
        cadence_sensor: control.is_none() && profile.speed_cadence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(services: &[GattService]) -> ServiceProfile {
        ServiceProfile::from_services(services.iter().copied())
    }

    #[test]
    fn ftms_wins_over_fec_and_wcps() {
        let plan = plan_services(&profile(&[
            GattService::WahooFitnessMachine,
            GattService::Fec,
            GattService::FitnessMachine,
        ]));
        assert_eq!(plan.control, Some(ControlService::Ftms));
        assert_eq!(
            plan.services()
                .iter()
                .filter(|kind| matches!(kind, ServiceKind::Control(_)))
                .count(),
            1,
            "exactly one control service may be set up"
        );
    }

    #[test]
    fn fec_is_the_fallback_and_wcps_the_last_resort() {
        assert_eq!(
            plan_services(&profile(&[
                GattService::Fec,
                GattService::WahooFitnessMachine
            ]))
            .control,
            Some(ControlService::Fec)
        );
        assert_eq!(
            plan_services(&profile(&[GattService::WahooFitnessMachine])).control,
            Some(ControlService::Wcps)
        );
        assert_eq!(plan_services(&profile(&[])).control, None);
    }

    // Commit 1b3d458: the Zwift Hub advertises HRS and FTMS; the Tickr X HRS and CSC.
    #[test]
    fn heart_rate_does_not_short_circuit_control_or_cadence() {
        let hub = plan_services(&profile(&[
            GattService::HeartRate,
            GattService::FitnessMachine,
            GattService::CyclingPower,
        ]));
        assert!(hub.heart_rate);
        assert_eq!(hub.control, Some(ControlService::Ftms));
        assert!(!hub.power_meter, "the trainer stream carries power");

        let tickr = plan_services(&profile(&[
            GattService::HeartRate,
            GattService::SpeedCadence,
        ]));
        assert!(tickr.heart_rate);
        assert!(tickr.cadence_sensor);
        assert_eq!(tickr.control, None);
    }

    #[test]
    fn a_standalone_power_meter_is_planned_when_no_trainer_control_exists() {
        let plan = plan_services(&profile(&[GattService::CyclingPower, GattService::Battery]));
        assert!(plan.power_meter);
        assert!(plan.battery);
        assert_eq!(plan.control, None);
        assert!(plan.drives_trainer_or_power());
    }

    // The Zwift Hub advertises HRS next to FTMS and is still a trainer.
    #[test]
    fn a_trainer_that_proxies_heart_rate_is_still_controllable() {
        let hub = profile(&[
            GattService::HeartRate,
            GattService::FitnessMachine,
            GattService::CyclingPower,
        ]);
        assert_eq!(infer_role(&hub), DeviceRole::Controllable);

        let fec = profile(&[GattService::HeartRate, GattService::Fec]);
        assert_eq!(infer_role(&fec), DeviceRole::Controllable);
    }

    #[test]
    fn a_standalone_strap_is_a_heart_rate_monitor() {
        let h10 = profile(&[GattService::HeartRate, GattService::Battery]);
        assert_eq!(infer_role(&h10), DeviceRole::HeartRate);
        // The H10 also advertises battery; the role never depends on that flag.
        let h10_without_battery = profile(&[GattService::HeartRate]);
        assert_eq!(infer_role(&h10_without_battery), DeviceRole::HeartRate);
    }

    #[test]
    fn a_power_meter_outranks_its_companion_services() {
        let meter = profile(&[
            GattService::CyclingPower,
            GattService::HeartRate,
            GattService::Battery,
        ]);
        assert_eq!(infer_role(&meter), DeviceRole::PowerMeter);
    }

    #[test]
    fn every_sensor_service_has_a_role_of_its_own() {
        for (service, role) in [
            (GattService::SpeedCadence, DeviceRole::SpeedCadence),
            (GattService::SmO2, DeviceRole::SmO2),
            (GattService::CoreTemp, DeviceRole::CoreTemp),
            (GattService::OpenBikeControl, DeviceRole::OpenBikeControl),
            (GattService::RaceController, DeviceRole::RaceController),
        ] {
            assert_eq!(infer_role(&profile(&[service])), role);
        }
    }

    #[test]
    fn a_device_offering_nothing_we_drive_is_generic() {
        assert_eq!(infer_role(&profile(&[])), DeviceRole::Generic);
        assert_eq!(
            infer_role(&profile(&[GattService::Battery])),
            DeviceRole::Generic
        );
    }
}

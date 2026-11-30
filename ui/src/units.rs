//! Display conversion for the rider's chosen unit system. The service stores metric values;
//! only the string a screen draws changes.

use crate::protocol::Units;

const KM_PER_MILE: f64 = 1.609_344;
const KG_PER_POUND: f64 = 0.453_592_37;

pub(crate) fn speed(kph: f64, units: Units) -> String {
    match units {
        Units::Metric => format!("{kph:.1}"),
        Units::Imperial => format!("{:.1}", kph / KM_PER_MILE),
    }
}

pub(crate) fn distance(km: f64, units: Units) -> String {
    match units {
        Units::Metric => format!("{km:.2}"),
        Units::Imperial => format!("{:.2}", km / KM_PER_MILE),
    }
}

pub(crate) fn speed_label(units: Units) -> &'static str {
    match units {
        Units::Metric => "KM/H",
        Units::Imperial => "MPH",
    }
}

pub(crate) fn distance_label(units: Units) -> &'static str {
    match units {
        Units::Metric => "KM",
        Units::Imperial => "MI",
    }
}

/// Weight in the unit the rider reads. The document keeps kilograms.
pub(crate) fn weight(kg: f64, units: Units) -> String {
    match units {
        Units::Metric => format!("{kg:.1}"),
        Units::Imperial => format!("{:.1}", kg / KG_PER_POUND),
    }
}

pub(crate) fn weight_label(units: Units) -> &'static str {
    match units {
        Units::Metric => "KG",
        Units::Imperial => "LB",
    }
}

/// A one-unit weight step in kilograms, matching the dial in either unit system.
pub(crate) fn weight_step(units: Units) -> f64 {
    match units {
        Units::Metric => 0.5,
        Units::Imperial => KG_PER_POUND,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imperial_speed_and_distance_convert_once() {
        assert_eq!(speed(16.09344, Units::Imperial), "10.0");
        assert_eq!(distance(1.609344, Units::Imperial), "1.00");
        assert_eq!(speed(30.0, Units::Metric), "30.0");
        assert_eq!(distance(5.0, Units::Metric), "5.00");
    }

    #[test]
    fn weight_and_its_step_follow_the_unit_system() {
        assert_eq!(weight(75.0, Units::Metric), "75.0");
        assert_eq!(weight(75.0, Units::Imperial), "165.3");
        assert_eq!(weight_label(Units::Metric), "KG");
        assert_eq!(weight_label(Units::Imperial), "LB");
        assert!(weight_step(Units::Imperial) < weight_step(Units::Metric));
    }
}

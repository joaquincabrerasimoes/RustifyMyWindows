//! Unit converter tables. Each unit is its size in the category's base unit; temperatures have
//! offsets and are handled apart.

pub struct Category {
    pub name: &'static str,
    pub units: &'static [(&'static str, f64)],
    /// The units it opens with.
    pub start: (usize, usize),
}

pub const TEMPERATURE: usize = 4;

pub const CATEGORIES: &[Category] = &[
    Category { name: "Length", start: (3, 7), units: &[("Nanometers", 1e-9), ("Millimeters", 1e-3), ("Centimeters", 1e-2), ("Meters", 1.0), ("Kilometers", 1e3), ("Inches", 0.0254), ("Yards", 0.9144), ("Feet", 0.3048), ("Miles", 1609.344), ("Nautical miles", 1852.0)] },
    Category { name: "Area", start: (1, 5), units: &[("Square centimeters", 1e-4), ("Square meters", 1.0), ("Hectares", 1e4), ("Square kilometers", 1e6), ("Square inches", 0.00064516), ("Square feet", 0.09290304), ("Square yards", 0.83612736), ("Acres", 4046.8564224), ("Square miles", 2589988.110336)] },
    Category {
        name: "Volume",
        start: (1, 7),
        units: &[("Milliliters", 1e-3), ("Liters", 1.0), ("Cubic meters", 1e3), ("Teaspoons (US)", 0.00492892159375), ("Tablespoons (US)", 0.01478676478125), ("Cups (US)", 0.2365882365), ("Pints (US)", 0.473176473), ("Gallons (US)", 3.785411784), ("Gallons (UK)", 4.54609), ("Cubic inches", 0.016387064), ("Cubic feet", 28.316846592)],
    },
    Category { name: "Weight and mass", start: (2, 5), units: &[("Milligrams", 1e-6), ("Grams", 1e-3), ("Kilograms", 1.0), ("Metric tons", 1e3), ("Ounces", 0.028349523125), ("Pounds", 0.45359237), ("Stone", 6.35029318), ("Short tons (US)", 907.18474), ("Long tons (UK)", 1016.0469088)] },
    Category { name: "Temperature", start: (0, 1), units: &[("Celsius", 1.0), ("Fahrenheit", 1.0), ("Kelvin", 1.0)] },
    Category { name: "Speed", start: (1, 2), units: &[("Meters per second", 1.0), ("Kilometers per hour", 1.0 / 3.6), ("Miles per hour", 0.44704), ("Feet per second", 0.3048), ("Knots", 1852.0 / 3600.0)] },
    Category { name: "Time", start: (3, 2), units: &[("Milliseconds", 1e-3), ("Seconds", 1.0), ("Minutes", 60.0), ("Hours", 3600.0), ("Days", 86400.0), ("Weeks", 604800.0), ("Years (365.25 days)", 31557600.0)] },
    Category { name: "Data", start: (3, 7), units: &[("Bits", 0.125), ("Bytes", 1.0), ("Kilobytes", 1e3), ("Megabytes", 1e6), ("Gigabytes", 1e9), ("Terabytes", 1e12), ("Kibibytes", 1024.0), ("Mebibytes", 1048576.0), ("Gibibytes", 1073741824.0), ("Tebibytes", 1099511627776.0)] },
    Category { name: "Energy", start: (1, 3), units: &[("Joules", 1.0), ("Kilojoules", 1e3), ("Calories", 4.184), ("Kilocalories", 4184.0), ("Watt-hours", 3600.0), ("Kilowatt-hours", 3.6e6), ("British thermal units", 1055.05585262)] },
    Category { name: "Power", start: (1, 2), units: &[("Watts", 1.0), ("Kilowatts", 1e3), ("Horsepower (US)", 745.6998715822702), ("Metric horsepower", 735.49875), ("BTU/hour", 0.2930710701722222)] },
    Category { name: "Pressure", start: (2, 4), units: &[("Pascals", 1.0), ("Kilopascals", 1e3), ("Bars", 1e5), ("Atmospheres", 101325.0), ("Pounds per square inch", 6894.757293168361), ("Millimeters of mercury", 133.322387415)] },
    Category { name: "Angle", start: (0, 1), units: &[("Degrees", 1.0), ("Radians", 180.0 / std::f64::consts::PI), ("Gradians", 0.9)] },
];

pub fn convert(cat: usize, from: usize, to: usize, v: f64) -> f64 {
    if from == to {
        return v;
    }
    if cat == TEMPERATURE {
        let c = match from {
            1 => (v - 32.0) / 1.8,
            2 => v - 273.15,
            _ => v,
        };
        return match to {
            1 => c * 1.8 + 32.0,
            2 => c + 273.15,
            _ => c,
        };
    }
    let u = CATEGORIES[cat].units;
    v * u[from].1 / u[to].1
}

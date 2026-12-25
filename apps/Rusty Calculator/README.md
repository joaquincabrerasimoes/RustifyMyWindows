# Rusty Calculator

A replacement for the Windows Calculator, written in Rust with no crates.

- **Standard** works left to right, like Windows' (2 + 3 × 4 = 20). **Scientific** and **Programmer** follow operator precedence and have parentheses.
- **Scientific**: powers, roots, logarithms, factorial, trigonometry in degrees, radians or gradians, inverse (2nd) and hyperbolic (hyp) functions.
- **Programmer**: hexadecimal, decimal, octal and binary side by side, 64/32/16/8-bit words, bitwise operators, shifts and rotations.
- **Converter**: length, area, volume, weight, temperature, speed, time, data, energy, power, pressure, angle.
- Memory, and a history that sits beside the keypad when the window is wide.

Real numbers are 64-bit floating point, shown with 15 significant digits.

## Keyboard

Digits and operators, Enter or `=`, Backspace, Esc (C), Delete (CE), F9 (±), `%`, Ctrl+C, Ctrl+V, Alt+1..3 (mode).
Scientific: `( ) ^ ! p` (π) `e` (exponent). Programmer: `A`-`F ( ) & | ^ ~ < > %` (mod).

Settings are in `%APPDATA%\RustyCalculator\settings.ini`; a crash is written to `crash.log` there.

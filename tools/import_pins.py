#!/usr/bin/env python3
"""Writes hardware/pins.json: which net each controller GPIO carries, read from the hardware repository.

    python3 tools/import_pins.py ../BADAPPLE-Magic-Control-Deck

Run it after a change to the boards; `cargo test` then names every pin the firmware has wrong. Only the three
controllers' own pins are copied.
"""

import json
import re
import sys
from pathlib import Path

CONTROLLERS = {
    # name: (board, reference, sheet with the chip's symbol)
    "core": ("BADAPPLE_Core", "U401", "core/mcu_nrf52840.kicad_sch"),
    "dongle": ("BADAPPLE_Dongle", "U201", "dongle/receiver.kicad_sch"),
    "touchbar": ("BADAPPLE_TouchBar", "U201", "touchbar/mcu_rp2350.kicad_sch"),
}
PIN = re.compile(r'\(pin \w+ \w+.*?\(name "([^"]+)".*?\(number "([^"]+)"', re.S)
GPIO = re.compile(r"(?:^|/)(P[01]\.\d\d|GPIO\d+)(?:/|$)")


def main() -> None:
    hardware = Path(sys.argv[1])
    netlist = json.loads((hardware / "tools/sch_gate_baseline.json").read_text())
    result = {}
    for name, (board, reference, sheet) in CONTROLLERS.items():
        nets = netlist[board][reference]["pins"]
        pins = {}
        for pin_name, number in PIN.findall((hardware / "hardware/project" / sheet).read_text()):
            gpio = GPIO.search(pin_name)
            if gpio and nets.get(number):
                pins[gpio[1]] = nets[number]
        result[name] = dict(sorted(pins.items(), key=lambda pin: [int(n) for n in re.findall(r"\d+", pin[0])]))
    target = Path(__file__).parent.parent / "hardware/pins.json"
    target.write_text(json.dumps(result, indent=2) + "\n")
    print(f"{target}: " + ", ".join(f"{name} {len(pins)}" for name, pins in result.items()))


if __name__ == "__main__":
    main()

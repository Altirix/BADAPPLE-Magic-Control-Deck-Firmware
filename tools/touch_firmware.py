#!/usr/bin/env python3
"""Makes the touch controller's firmware file from Apple's.

    python tools/touch_firmware.py Multitouch.im4p

Takes Apple's `Multitouch.im4p`, or the property list inside it, and writes `firmware/touchbar/touch-firmware.bin`
in the format of Linux's `apple_z2` driver. A compressed `.im4p` needs `pip install pyliblzfse`.

If the file holds the firmware of more than one device it lists them: choose one with `--key`.

Follows `asahi_firmware/multitouch.py` of the Asahi Linux installer (MIT licence, see THIRD_PARTY.md).
"""

import argparse
import plistlib
import struct
import xml.etree.ElementTree as ET
from pathlib import Path

TARGET = Path(__file__).parent.parent / "firmware/touchbar/touch-firmware.bin"
# What Apple's names for a Touch Bar's controller start with, on the Macs that Linux supports.
TOUCH_BAR = "C1FB"

START, WORDS, CALIBRATION = 0, 1, 2


def der(data: bytes) -> list[tuple[int, bytes]]:
    """The elements of a DER sequence: tag and content."""
    elements = []
    at = 0
    while at < len(data):
        tag, length = data[at], data[at + 1]
        at += 2
        if length & 0x80:
            size = length & 0x7F
            length = int.from_bytes(data[at : at + size], "big")
            at += size
        if at + length > len(data):
            raise SystemExit("The .im4p file is cut off.")
        elements.append((tag, data[at : at + length]))
        at += length
    return elements


def unpack(data: bytes) -> bytes:
    """Takes the property list out of an .im4p file. Anything else is returned as it is."""
    if data[:1] != b"\x30":
        return data
    magic, _name, _description, (_, payload), *rest = der(der(data)[0][1])
    if magic[1] != b"IM4P":
        raise SystemExit("This is not an .im4p file.")
    if payload[:3] == b"bvx":
        try:
            import liblzfse
        except ImportError:
            raise SystemExit("The file is compressed. Run: pip install pyliblzfse") from None
        payload = liblzfse.decompress(payload)
    elif any(tag == 0x30 for tag, _ in rest) and b"<" not in payload[:64]:
        raise SystemExit("The file is compressed in a way this tool does not know, or encrypted.")
    return payload


def parse(data: bytes) -> dict:
    """Reads the property list. Apple's leaves out repeated parts and refers to them by number."""
    root = ET.fromstring(data.rstrip(b"\0"))
    known = {}

    def resolve(element: ET.Element) -> ET.Element:
        if "IDREF" in element.attrib:
            return known[element.attrib["IDREF"]]
        copy = ET.Element(element.tag)
        copy.text = element.text
        if "ID" in element.attrib:
            known[element.attrib["ID"]] = copy
        copy.extend([resolve(child) for child in element])
        return copy

    root = resolve(root)
    if root.tag != "plist":
        plist = ET.Element("plist")
        plist.append(root)
        root = plist
    return plistlib.loads(ET.tostring(root))


def part(kind: int, data: bytes) -> bytes:
    return struct.pack("<II", kind, len(data)) + data + bytes(-len(data) % 4)


def convert(steps: list[dict]) -> bytes:
    """One device's list of steps, as the driver reads it."""
    result = struct.pack("<4sI", b"Z2FW", 1)
    for step in steps:
        if step["Type"] == "Config":
            result += part(START, step["Config"]["SPI Config"]["Init Payload"])
    for step in steps:
        match step["Type"]:
            case "Binary":
                payload = step["Payload"]
                header = struct.pack("<HI", (len(payload) + 3) // 4, step["Address"])
                block = struct.pack("<H", 0x3001) + header + struct.pack("<H", sum(header))
                result += part(WORDS, block + payload + struct.pack("<I", sum(payload)))
            case "Property":
                result += struct.pack("<II", CALIBRATION, step["Address"])
            case "RequestCalibration":
                result += part(WORDS, struct.pack("<H", 0x1F01))
            case "ReadModifyWrite":
                body = struct.pack("<III", step["Address"], step["Mask"], step["Value"])
                result += part(WORDS, struct.pack("<H", 0x1E33) + body + struct.pack("<H", sum(body)))
    return result


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("file", type=Path)
    parser.add_argument("--key", help="which device's firmware to take")
    parser.add_argument("--output", type=Path, default=TARGET)
    options = parser.parse_args()

    devices = parse(unpack(options.file.read_bytes()))
    found = [options.key] if options.key else [key for key in devices if key.startswith(TOUCH_BAR)]
    if len(found) != 1 or found[0] not in devices:
        raise SystemExit("Choose the Touch Bar's with --key. The file has: " + ", ".join(devices))
    firmware = convert(devices[found[0]])
    options.output.write_bytes(firmware)
    print(f"{options.output}: {found[0]}, {len(firmware)} bytes")


if __name__ == "__main__":
    main()

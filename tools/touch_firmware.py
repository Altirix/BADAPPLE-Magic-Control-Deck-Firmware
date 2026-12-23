#!/usr/bin/env python3
"""Makes the touch controller's firmware file from Apple's.

    python tools/touch_firmware.py A2141
    python tools/touch_firmware.py A1990

With a model it takes Apple's file out of the T2 chip's system files, from Apple's own server. For the A2141 that is
90 KB. The A1990's file is inside a disk image: that is 180 MB, and needs 7-Zip.

    python tools/touch_firmware.py J152f_Multitouch.im4p
    python tools/touch_firmware.py J680.mtprops

With a file it takes that one: a `Multitouch.im4p`, or a property list. A compressed `.im4p` needs
`pip install pyliblzfse`.

Writes `firmware/touchbar/touch-firmware-a1990.bin` or `-a2141.bin`, in the format of Linux's `apple_z2` driver.

Follows `asahi_firmware/multitouch.py` of the Asahi Linux installer (MIT licence, see THIRD_PARTY.md). The A1990's
older kind of file is worked out from the file itself.
"""

import argparse
import io
import plistlib
import shutil
import struct
import subprocess
import tempfile
import urllib.request
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

TARGET = Path(__file__).parent.parent / "firmware/touchbar"
# What Apple's names for a Touch Bar's controller start with.
TOUCH_BAR = "C1FB"
# The controllers of the two models. The A2141 was made in two kinds, whose firmware is the same.
MODELS = {"C1FB0,3": "a1990", "C1FB0,5": "a2141", "C1FB0,8": "a2141"}

# bridgeOS 10.6, the T2 chip's system, for every Mac that has one.
BRIDGE_OS = (
    "https://updates.cdn-apple.com/2026SummerFCS/fullrestores/122-17203/B40435E5-04B8-497D-9ACC-315652D4330A/"
    "iBridge2,1,iBridge2,10,iBridge2,12,iBridge2,14,iBridge2,15,iBridge2,16,iBridge2,19,iBridge2,20,iBridge2,21,"
    "iBridge2,22,iBridge2,3,iBridge2,4,iBridge2,5,iBridge2,6,iBridge2,7,iBridge2,8_10.6_23P6068_Restore.ipsw"
)
A2141_FILE = "Firmware/J152f_Multitouch.im4p"
SYSTEM_IMAGE = "094-92905-079.dmg"
A1990_FILE = "usr/share/firmware/multitouch/J680.mtprops"
SEVEN_ZIP = ("7z", "7zz", r"C:\Program Files\7-Zip\7z.exe")

START, WORDS, CALIBRATION = 0, 1, 2


class Remote(io.RawIOBase):
    """A file on a server, of which only the parts that are read are fetched."""

    def __init__(self, url: str) -> None:
        self.url, self.at = url, 0
        with urllib.request.urlopen(urllib.request.Request(url, method="HEAD")) as answer:
            self.size = int(answer.headers["Content-Length"])

    def readable(self) -> bool:
        return True

    def seekable(self) -> bool:
        return True

    def tell(self) -> int:
        return self.at

    def seek(self, offset: int, whence: int = io.SEEK_SET) -> int:
        self.at = offset + {io.SEEK_SET: 0, io.SEEK_CUR: self.at, io.SEEK_END: self.size}[whence]
        return self.at

    def readinto(self, buffer: memoryview) -> int:
        end = min(self.size, self.at + len(buffer))
        if self.at >= end:
            return 0
        part = urllib.request.Request(self.url, headers={"Range": f"bytes={self.at}-{end - 1}"})
        with urllib.request.urlopen(part) as answer:
            if answer.status != 206:
                raise SystemExit("The server does not send parts of the file.")
            data = answer.read()
        buffer[: len(data)] = data
        self.at += len(data)
        return len(data)


def fetch(model: str) -> bytes:
    """Gets Apple's file for a model from Apple."""
    seven_zip = next(filter(None, map(shutil.which, SEVEN_ZIP)), None)
    if model == "a1990" and not seven_zip:
        raise SystemExit("This needs 7-Zip. Run: winget install 7zip.7zip")
    print("Fetching from Apple...")
    with zipfile.ZipFile(io.BufferedReader(Remote(BRIDGE_OS), 1 << 20)) as archive:
        if model == "a2141":
            return archive.read(A2141_FILE)
        with tempfile.TemporaryDirectory() as folder:
            image = archive.extract(SYSTEM_IMAGE, folder)
            subprocess.run(
                [seven_zip, "x", "-y", f"-o{folder}", image, A1990_FILE], check=True, stdout=subprocess.DEVNULL
            )
            return (Path(folder) / A1990_FILE).read_bytes()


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


def write_register(step: dict) -> bytes:
    body = struct.pack("<III", step["Address"], step["Mask"], step["Value"])
    return part(WORDS, struct.pack("<H", 0x1E33) + body + struct.pack("<H", sum(body)))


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
                result += write_register(step)
    return result


def convert_older(device: dict) -> bytes:
    """The same from the older kind of file: the program is one block, ready to send, and the rest is a list."""
    settings = parse(device["Firmware Config"])
    result = struct.pack("<4sI", b"Z2FW", 1) + part(START, device["Constructed Firmware"])
    for step in settings["Calibration Sequence"]:
        result += struct.pack("<II", CALIBRATION, step["Address"])
    for step in settings["Boot Sequence"]:
        if step.get("Action") == "RequestCalibration":
            result += part(WORDS, struct.pack("<H", 0x1F01))
        else:
            result += write_register(step)
    return result


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("source", help="A1990, A2141, or Apple's file")
    parser.add_argument("--key", help="which device's firmware to take, if the file has several")
    parser.add_argument("--output", type=Path)
    options = parser.parse_args()

    model = options.source.lower()
    data = fetch(model) if model in MODELS.values() else Path(options.source).read_bytes()
    devices = parse(unpack(data))
    found = [options.key] if options.key else [key for key in devices if key.startswith(TOUCH_BAR)]
    if len(found) != 1 or found[0] not in devices:
        raise SystemExit("Choose the Touch Bar's with --key. The file has: " + ", ".join(devices))
    key = found[0]
    if not options.output and key not in MODELS:
        raise SystemExit(f"{key} is not from an A1990 or A2141. To write it all the same, use --output.")
    output = options.output or TARGET / f"touch-firmware-{MODELS[key]}.bin"
    device = devices[key]
    firmware = convert(device) if isinstance(device, list) else convert_older(device)
    output.write_bytes(firmware)
    print(f"{output}: {key}, {len(firmware)} bytes")


if __name__ == "__main__":
    main()

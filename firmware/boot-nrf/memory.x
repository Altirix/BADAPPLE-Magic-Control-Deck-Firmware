/* nRF52840: the bootloader's own place. The rest is in `deck_core::update::NRF52840`. */
MEMORY
{
  FLASH : ORIGIN = 0x00000000, LENGTH = 32K
  RAM : ORIGIN = 0x20000000, LENGTH = 256K
}

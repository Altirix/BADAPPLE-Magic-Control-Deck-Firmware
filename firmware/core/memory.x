/* nRF52840: the whole chip but the last four pages, where `src/storage.rs` keeps the settings and the pairings. A bootloader will take the first pages once updates over USB are in. */
MEMORY
{
  FLASH : ORIGIN = 0x00000000, LENGTH = 1008K
  RAM : ORIGIN = 0x20000000, LENGTH = 256K
}

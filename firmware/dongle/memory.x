/* nRF52840: the place of the program that runs, as in `deck_core::update::NRF52840`. */
MEMORY
{
  FLASH : ORIGIN = 0x00009000, LENGTH = 484K
  RAM : ORIGIN = 0x20000000, LENGTH = 256K
}

/* nRF52840: the whole chip. A bootloader will take the first pages once updates over USB are in. */
MEMORY
{
  FLASH : ORIGIN = 0x00000000, LENGTH = 1024K
  RAM : ORIGIN = 0x20000000, LENGTH = 256K
}

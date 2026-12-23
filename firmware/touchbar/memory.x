/* RP2354A: the place of the program that runs, as in `deck_core::update::RP2354A`. The start block is the bootloader's
   business, and does no harm here. */
MEMORY
{
  FLASH : ORIGIN = 0x10009000, LENGTH = 512K
  RAM : ORIGIN = 0x20000000, LENGTH = 512K
}

SECTIONS
{
  .start_block : ALIGN(4)
  {
    __start_block_addr = .;
    KEEP(*(.start_block));
    KEEP(*(.boot_info));
  } > FLASH
} INSERT AFTER .vector_table;

_stext = ADDR(.start_block) + SIZEOF(.start_block);

SECTIONS
{
  .end_block : ALIGN(4)
  {
    __end_block_addr = .;
    KEEP(*(.end_block));
    __flash_binary_end = .;
  } > FLASH
} INSERT AFTER .uninit;

PROVIDE(start_to_end = __end_block_addr - __start_block_addr);
PROVIDE(end_to_start = __start_block_addr - __end_block_addr);

# Our config lines, after Armada's overrides (the release, CONFIG_LOCALVERSION, comes from the PKGBUILD).
# No built-in initramfs (ours comes from the boot loader: thor-boot); the hostname; binder's devices left
# to binderfs (Waydroid makes them); DMA-BUF heaps (Android's allocators use /dev/dma_heap/system, which
# Waydroid passes into the container); the console turned (fbcon=rotate:1 on the command line: the panels
# are portrait), as ROCKNIX's config has it; the PMIC's clock built in, so the system clock is set from it
# at boot (RTC_HCTOSYS), as ROCKNIX's; the TEO idle governor beside menu (thor-system's tmpfiles.d
# selects it: on an SM8550 handheld PB-OS measured the same frame rates at 6.54 W against 6.84, 2-5 °C
# cooler); Landlock, which pacman's download sandbox needs (without it every download fails: "Landlock is
# not supported by the kernel"; arm64's defconfig leaves it out, though CONFIG_LSM lists it); ramoops built
# in, with the console in it, for the device tree's ramoops region (thor-0006: the kernel's log kept over a
# reset, in /sys/fs/pstore on the next boot); ath12k's debug messages, off unless asked for with its
# debug_mask parameter (the Wi-Fi's power save was investigated with them).
CONFIG_INITRAMFS_SOURCE=""
CONFIG_DEFAULT_HOSTNAME="thor"
CONFIG_ANDROID_BINDER_DEVICES=""
CONFIG_DMABUF_HEAPS=y
CONFIG_DMABUF_HEAPS_SYSTEM=y
CONFIG_FRAMEBUFFER_CONSOLE_ROTATION=y
CONFIG_RTC_DRV_PM8XXX=y
CONFIG_CPU_IDLE_GOV_TEO=y
CONFIG_SECURITY_LANDLOCK=y
CONFIG_PSTORE_RAM=y
CONFIG_PSTORE_CONSOLE=y
CONFIG_ATH12K_DEBUG=y

#!/bin/bash
# The recovery environment: the recovery interface on systemd with the
# network, and the boot trust manager with what its repairs need, from its
# module of the images. It boots to its own system and never switches to
# another root.
#
# The build gives the interface program and the keyboard layout in
# environment variables.

# Wireless drivers of laptops from about 2013 on.
WIRELESS_DRIVERS='iwlwifi iwlmvm
  rtw88_8821ce rtw88_8822be rtw88_8822ce
  rtw89_8851be rtw89_8852ae rtw89_8852be rtw89_8852ce
  mt7921e mt7925e
  ath10k_pci ath11k_pci ath12k'

# Wired drivers of laptops and USB adapters.
ETHERNET_DRIVERS='e1000e igc r8169 r8152 ax88179_178a cdc_ether virtio_net'

# Disks, their arrays and encryption, and the filesystems on them.
STORAGE_DRIVERS='nvme vmd ahci sd_mod mmc_block sdhci_pci sdhci_acpi
  virtio_blk virtio_scsi usb_storage uas raid1 dm_crypt xts aesni_intel
  loop vfat nls_cp437 nls_ascii nls_utf8 nls_iso8859_1 ext4 efivarfs'

# Keyboards and pointers on USB, the PS/2 port and I2C.
INPUT_DRIVERS='=drivers/hid =drivers/input/keyboard =drivers/input/mouse
  =drivers/input/rmi4 =drivers/input/serio evdev xhci_pci ehci_pci usbhid
  i2c_hid_acpi i2c_designware_platform i2c_designware_pci intel_lpss_pci
  =drivers/pinctrl virtio_pci virtio_input'

# Firmware of chips that no laptop carries.
UNUSED_FIRMWARE='ath11k/QCN9074 intel/ish LENOVO/ish dell/ish HP/ish'

# Firmware of the Intel cards before 2013, whose driver is left out.
OLD_INTEL_FIRMWARE='100 105 135 1000 2000 2030 5000 5150 6000 6000g2a
  6000g2b 6050'

check() {
  return 255
}

depends() {
  echo 'puavo-boot-trust-manager systemd systemd-udevd systemd-journald
    systemd-timesyncd udev-rules dbus dm mdraid tpm2-tss busybox'
  return 0
}

installkernel() {
  instmods cfg80211 mac80211 ccm gcm cmac ctr af_packet
  instmods ${WIRELESS_DRIVERS} ${ETHERNET_DRIVERS} ${STORAGE_DRIVERS}
  instmods ${INPUT_DRIVERS}

  install_iwlwifi_fallbacks

  local firmware
  for firmware in ${UNUSED_FIRMWARE}; do
    rm --recursive --force "${initdir}/usr/lib/firmware/${firmware}"
  done
  for firmware in ${OLD_INTEL_FIRMWARE}; do
    rm --force \
      "${initdir}/usr/lib/firmware/intel/iwlwifi/iwlwifi-${firmware}-"* \
      "${initdir}/usr/lib/firmware/iwlwifi-${firmware}-"*
  done
}

# Installs for each Intel wireless firmware the driver asks for, and the
# firmware package lacks, the newest older version the driver accepts. The
# driver asks for the names at the top of the firmware directory.
install_iwlwifi_fallbacks() {
  local directory=/usr/lib/firmware
  local wanted firmware wanted_version candidate candidate_version
  local fallback fallback_version
  for wanted in $(modinfo --set-version="${kernel}" --field=firmware \
                    iwlwifi); do
    if [[ ${wanted} != *.ucode || -e ${initdir}${directory}/${wanted} ]]; then
      continue
    fi

    # iwlwifi-gl-c0-fm-c0-93.ucode is the firmware iwlwifi-gl-c0-fm-c0 in
    # version 93.
    firmware=${wanted%-*}
    wanted_version=${wanted##*-}
    wanted_version=${wanted_version%.ucode}

    fallback=''
    fallback_version=0
    for candidate in "${dracutsysrootdir}${directory}/${firmware}"-*.ucode; do
      candidate_version=${candidate##*-}
      candidate_version=${candidate_version%.ucode}
      if [[ ${candidate_version} == *[!0-9]* ]]; then
        continue
      fi
      if (( candidate_version <= wanted_version
            && candidate_version > fallback_version )); then
        fallback=${candidate}
        fallback_version=${candidate_version}
      fi
    done

    if [[ -n ${fallback} ]]; then
      inst "${fallback#"${dracutsysrootdir}"}"
    fi
  done
}

install() {
  inst_binary "${RECOVERY_INTERFACE}" /usr/bin/recovery-interface

  install_network
  install_login_manager

  # The authorities of the system certify the recovery service.
  inst_simple /etc/ssl/certs/ca-certificates.crt

  # What the interface and the repairs run beside what the module of the
  # boot trust manager installs. Busybox gives the common commands.
  inst_multiple \
    cut \
    losetup \
    tpm2_getcap \
    tpm2_pcrread \
    /usr/lib/puavo-ltsp-install/puavo-reset-tpm

  local script
  for script in is-in-setup-mode is-secure-boot-enabled is-tpm-cleared \
                is-tpm-working clear-pin-change-request; do
    inst_simple "${moddir}/${script}" "/usr/lib/puavo-recovery/${script}"
  done

  # The images divert systemd-shutdown to a script for their network root,
  # which this environment does not have.
  rm "${initdir}${systemdutildir}/systemd-shutdown"
  inst_binary "${systemdutildir}/systemd-shutdown.distrib" \
    "${systemdutildir}/systemd-shutdown"

  inst_simple "${moddir}/mdadm.conf" /etc/mdadm/mdadm.conf
  mkdir --parents "${initdir}/usr/share/keymaps"
  ckbcomp "${RECOVERY_KEYMAP}" \
    > "${initdir}/usr/share/keymaps/console.kmap"

  inst_simple "${moddir}/puavo-recovery-interface.service" \
    "${systemdsystemunitdir}/puavo-recovery-interface.service"
  "${SYSTEMCTL}" --quiet --root "${initdir}" enable \
    puavo-recovery-interface.service
  "${SYSTEMCTL}" --quiet --root "${initdir}" set-default multi-user.target

  # sysusers leaves the password files unreadable, which only root may pack.
  # A package build does not run as root.
  chmod u+r "${initdir}/etc/shadow" "${initdir}/etc/gshadow"

  # Only a debug build has a shell.
  "${SYSTEMCTL}" --quiet --root "${initdir}" mask emergency.service \
    rescue.service

  # The boot path of the images, which opens the disk and checks it before
  # the switch to its root, must not start here.
  "${SYSTEMCTL}" --quiet --root "${initdir}" mask \
    puavo-boot-trust-manager.service puavo-ensure-boot-vault-closed.service
}

install_network() {
  local network_manager_version
  network_manager_version=$(NetworkManager --version)

  inst_multiple NetworkManager wpa_supplicant
  inst_multiple -o /usr/{lib,libexec}/nm-daemon-helper
  inst_libdir_file \
    "NetworkManager/${network_manager_version}/libnm-device-plugin-wifi.so"

  inst_multiple "${dbussystem}/org.freedesktop.NetworkManager.conf" \
    "${dbussystem}/wpa_supplicant.conf" \
    "${systemdsystemunitdir}/NetworkManager.service" \
    "${systemdsystemunitdir}/wpa_supplicant.service"
  "${SYSTEMCTL}" --quiet --root "${initdir}" enable NetworkManager.service \
    wpa_supplicant.service
  # The supplicant runs in the group of the system that may use it.
  grep '^netdev:' "${dracutsysrootdir}/etc/group" >> "${initdir}/etc/group"
}

# The login manager restarts the device into the setup of the firmware.
install_login_manager() {
  inst_multiple "${systemdutildir}/systemd-logind" \
    "${systemdsystemunitdir}/systemd-logind.service" \
    "${dbussystem}/org.freedesktop.login1.conf" \
    "${dbussystemservices}/org.freedesktop.login1.service"
  inst_simple "${moddir}/logind.conf" \
    /etc/systemd/logind.conf.d/puavo-recovery.conf
  "${SYSTEMCTL}" --quiet --root "${initdir}" add-wants multi-user.target \
    systemd-logind.service
}

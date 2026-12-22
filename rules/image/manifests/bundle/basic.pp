class image::bundle::basic {
  include ::avahi_daemon
  include ::benchmarks
  include ::disable_drrs_conditionally
  include ::disable_hp_accel_module
  include ::docker
  include ::extra_boot_scripts
  include ::gdm
  include ::grub
  include ::hwquirks
  include ::image::bundle::core
  include ::infotv
  include ::motd
  include ::munin
  include ::ncurses
  include ::nginx
  include ::nightly_updates
  include ::nss
  include ::openntpd
  include ::pam
  include ::plymouth
  include ::puavo_bash_completions
  include ::puavo_external_files
  include ::puavomenu
  include ::puavo_shutdown
  include ::rpcgssd
  include ::ssh_client
  include ::ssh_server
  include ::sysctl
  include ::syslog
  include ::tailscale
  include ::tlp
  include ::tmux
  include ::udev
  include ::users
  include ::use_urandom
  include ::woeusb
  include ::wtmpdb
  include ::zram_configuration

  Package <| title == ltsp-client
          or title == puavo-ltsp-client
          or title == puavo-ltsp-install |>
}

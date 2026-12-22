class tailscale {
  include ::apt::tailscale
  include ::puavo_conf

  file {
    '/var/lib/tailscale':
      ensure  => directory,
      mode    => '0700',
      require => Package['tailscale'];

    '/etc/systemd/system/tailscaled.service.d':
      ensure => directory;

    '/etc/systemd/system/tailscaled.service.d/puavo.conf':
      source  => 'puppet:///modules/tailscale/tailscaled_override.conf',
      require => File['/etc/systemd/system/tailscaled.service.d'];
  }

  ::puavo_conf::definition {
    'puavo-tailscale.json':
      source => 'puppet:///modules/tailscale/puavo-tailscale.json';
  }

  package {
    'tailscale':
      ensure  => present,
      require => File['/etc/apt/sources.list.d/tailscale.sources'];
  }
}

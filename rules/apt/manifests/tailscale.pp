class apt::tailscale {
  file {
    '/usr/share/keyrings/tailscale-archive-keyring.gpg':
      source => 'puppet:///modules/apt/tailscale-archive-keyring.gpg';

    '/etc/apt/sources.list.d/tailscale.sources':
      content => template('apt/tailscale.sources'),
      notify  => Exec['apt update'],
      require => File['/usr/share/keyrings/tailscale-archive-keyring.gpg'];
  }
}

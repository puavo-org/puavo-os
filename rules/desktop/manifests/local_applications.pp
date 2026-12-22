class desktop::local_applications {
  file { '/usr/local/share/applications':
    ensure => directory,
    mode   => '0755',
  }
}

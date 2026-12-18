class systemd {
  include ::packages
  include ::systemd::sysusers

  file {
    '/etc/pam.d/systemd-user':
      require => Package['libpam-runtime'],
      source  => 'puppet:///modules/systemd/etc_pam.d_systemd-user';

    '/etc/security/puavo-gdm-audio.conf':
      require => Package['libpam-runtime'],
      source  => 'puppet:///modules/systemd/puavo-gdm-audio.conf';

    '/usr/local/sbin/puavo-has-gdm-session':
      mode    => '0755',
      require => Package['systemd'],
      source  => 'puppet:///modules/systemd/puavo-has-gdm-session';

    '/etc/systemd/journald.conf':
      require => Package['systemd'],
      source  => 'puppet:///modules/systemd/journald.conf';

    '/etc/systemd/system.conf':
      require => Package['systemd'],
      source  => 'puppet:///modules/systemd/system.conf';

    # set graphical target as the default in case set_systemd_default_target
    # is not run (the exam hosttype should not need it)
    '/etc/systemd/system/default.target':
      ensure => link,
      target => '/usr/lib/systemd/system/graphical.target';

    '/etc/tmpfiles.d/tmp.conf':
      require => Package['systemd'],
      source  => 'puppet:///modules/systemd/etc_tmpfiles.d_tmp.conf';
  }

  Package <|
       title == libpam-runtime
    or title == systemd
  |>
}

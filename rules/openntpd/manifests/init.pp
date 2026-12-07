class openntpd {
  include ::packages

  file {
    '/etc/default/openntpd':
      require => Package['openntpd'],
      source  => 'puppet:///modules/openntpd/etc_default_openntpd';
  }

  Package <| title == openntpd |>
}

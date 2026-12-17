class wtmpdb {
  include ::packages

  file {
    '/etc/logrotate.d/wtmpdb':
      require => Package['logrotate'],
      source  => 'puppet:///modules/wtmpdb/logrotate-puavo-wtmpdb';

    '/etc/tmpfiles.d/puavo-wtmpdb-log.conf':
      require => Package['systemd'],
      source  => 'puppet:///modules/wtmpdb/tmpfiles-puavo-wtmpdb-log.conf';
  }

  Package <|
       title == logrotate
    or title == systemd
    or title == wtmpdb
  |>
}

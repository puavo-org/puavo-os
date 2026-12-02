class bootserver_ddns {
  include ::packages
  include ::puavo_conf

  file {
    '/etc/apparmor.d/local/usr.sbin.kea-dhcp4':
      require => [ File['/usr/local/lib/puavo-kea-update-ddns']
                 , Package['kea-dhcp4-server'] ],
      source  => 'puppet:///modules/bootserver_ddns/apparmor-usr.sbin.kea-dhcp4';

    '/etc/apparmor.d/usr.local.lib.puavo-update-ddns':
      require => File['/usr/local/lib/puavo-update-ddns'],
      source  => 'puppet:///modules/bootserver_ddns/apparmor-usr.local.lib.puavo-update-ddns';

    '/etc/bind/named.conf.options':
      group   => 'bind',
      require => Package['bind9'],
      source  => 'puppet:///modules/bootserver_ddns/named.conf.options';

    '/etc/logrotate.d/dnsmasq':
      source  => 'puppet:///modules/bootserver_ddns/etc_logrotate.d_dnsmasq';

    '/etc/sudoers.d/puavo-update-ddns':
      mode    => '0440',
      require => Package['sudo'],
      source  => 'puppet:///modules/bootserver_ddns/etc_sudoers.d_puavo-update-ddns';

    '/usr/local/lib/puavo-kea-update-ddns':
      mode    => '0755',
      require => [ File['/etc/sudoers.d/puavo-update-ddns']
                 , File['/usr/local/lib/puavo-update-ddns'] ],
      source  => 'puppet:///modules/bootserver_ddns/puavo-kea-update-ddns';

    '/usr/local/lib/puavo-update-ddns':
      mode    => '0755',
      source  => 'puppet:///modules/bootserver_ddns/puavo-update-ddns';
  }

  ::puavo_conf::definition {
    'puavo-admin-logging-dnsmasq.json':
      source => 'puppet:///modules/bootserver_ddns/puavo-admin-logging-dnsmasq.json';
  }

  ::puavo_conf::script {
    'setup_dhcpd':
      require => [ Package['moreutils']
                 , Package['ruby-ipaddress'] ],
      source  => 'puppet:///modules/bootserver_ddns/setup_dhcpd';

    'setup_dns':
      require => [ File['/usr/local/lib/puavo-kea-update-ddns']
                 , Package['bind9']
                 , Package['bind9-utils']
                 , Package['ipcalc']
                 , Package['kea-dhcp4-server']
                 , Package['moreutils'] ],
      source  => 'puppet:///modules/bootserver_ddns/setup_dns';
  }

  Package <| title == 'bind9'
          or title == 'bind9-utils'
          or title == 'dnsmasq'
          or title == 'ipcalc'
          or title == 'kea-dhcp4-server'
          or title == 'moreutils'
          or title == 'puavo-core'
          or title == 'ruby-ipaddress'
          or title == 'sudo' |>
}

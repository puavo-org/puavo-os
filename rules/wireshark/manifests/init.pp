class wireshark {
  include ::packages
  include ::puavo_conf

  ::puavo_conf::definition {
    'puavo-wireshark.json':
      source => 'puppet:///modules/wireshark/puavo-wireshark.json';
  }

  ::puavo_conf::script {
    'setup_wireshark':
      require => Package['wireshark'],
      source  => 'puppet:///modules/wireshark/setup_wireshark';
  }

  Package <| title == wireshark |>
}

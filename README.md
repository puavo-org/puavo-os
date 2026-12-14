# Puavo OS

To build images with these sources,
your build environment should be a Debian GNU/Linux
installation.  To build images with "Bullseye"-version,
use the "bullseye"-branch.  To build images with "Bookworm"-version,
use the "bookworm"-branch.  The build host should probably be
of the same version your target image is.  As of May 2024,
our main production version is Bullseye and Bookworm
is under active development.

After cloning the repository, you should also update
submodules (unless the repository was cloned with parameter --recursive):

    git submodule init
    git submodule update

Run `make check-buildhost` to check the image build prerequisites without
changing the host. On Debian Trixie, run `make setup-buildhost` once to
install the tools if needed. Builds still use sudo for rootfs and image
operations, but never run host setup automatically.

If the host clock is behind, APT can reject a newly signed repository index.
Use `make timesync=yes rootfs-update` to set the host clock once before the
build with `sudo ntpdig -S 0.debian.pool.ntp.org` (Debian package
`ntpsec-ntpdig`). This is off by default. If synchronization fails, the
build stops.

Caching is optional. Set `PUAVO_CACHE_PROXY=host:port` to use an existing
proxy. To provision a local cache instead, run `make setup-squid`. This
replaces the host's Squid configuration and restarts the service. Builds
automatically detect the Puavo Squid configuration.

The build creates `imagebuilds/` and `puavo-os-images/` under
`PUAVO_BUILD_DIR` (default `/home`). To relocate the build, export
this variable before running make. `PUAVO_ROOTFS` and `PUAVO_IMAGES`
override the individual paths. Changing the workspace does not require
rerunning host setup or moving the proxy cache.

To build a Puavo OS image:

    make rootfs-debootstrap
    make rootfs-update
    make rootfs-image

The `rootfs-update` target first builds the Debian packages in a
separate builder rootfs (`builder-${class}` next to the image rootfs)
and copies the resulting archive into the image rootfs. The builder
persists between builds, so unchanged packages are not rebuilt. Each builder
refreshes APT at startup and again when the local archive changes. A failed
refresh stops the build and is retried on the next run.

The `hsm` class shares the `allinone` builder (`hsm_debs_builder`). Removing
a builder rotates its module signing key.

For a release, set `<class>_release_name` for each requested class. Run
`make build-all-images` or name individual targets in the same invocation,
for example:

    make -j2 build-allinone-image build-hsm-image \
        allinone_release_name=example hsm_release_name=example

Each builder runs once per invocation. Its lock covers the package update
and all archive and signing-key copies. Independent builders and image
updates can run in parallel with `-j`. Use separate image rootfs directories
for concurrent builds of the same class.

Run `make help` to get help.

Note: As the build process scouts some parameters from the runtime
environment, building it under a puavo-os session might require
some manual steps not yet documented here. If `/tmp` is a ramdisk,
allow at least 16 GB of RAM for the build.

## Using Puavo OS images

Puavo OS image is not very useful in itself.
Puavo OS is designed to be used with a Puavo Web
server, that is used to manage user accounts
and devices.

A Puavo OS image can be used to boot a system with PXE
in case a suitably configured network boot server
is available.  To install a host with a removable drive,
a separate _installation image_ is required.
You can try using ``puavo-make-install-disk`` to create
one, or simply check out https://puavo.org for
some example installation images.

An installation image can be booted in "live"-mode
to test hardware compatibility with Puavo OS.
When booted in "normal" boot mode, an installation
should be performed.  To install, a login to
a Puavo Server is required to make it possible to
manage the host.  In case a Puavo Server is not
available, the instructions in
https://github.com/puavo-org/puavo-standalone
can be followed to setup a test server.
Do not use the test server in production before
understanding how it works and setting up
passwords properly.

## The "config"-directory

The "config"-directory contains various configurations for the image.

The file "config/rootca.pem" is a CA-certificate that will be copied to
image "/etc/puavo-image/rootca.pem" at image build time.  The default file
is compatible with the CA-infrastructure set up by Opinsys, the company
behind Puavo, BUT if you are running Puavo on your own, non-Opinsys
infrastructure, you should replace that with your own CA-certificate.

The values in "config/puavo_conf.json" override default values
for puavo-conf variables.

## Copyright

Almost all files here are copyright (C) Opinsys Oy.  They are licensed
under GPLv2+, that is, either version 2 of the GPL License, or (at your
option) any later version.

The exceptions to that are most files under rules/gnome_shell_extensions,
which are subject to copyright and license terms specified on the extension
files themselves.  Also, the "jetpipe"-script is taken from The LTSP Project
files, and is copyright by Canonical Ltd. (likewise GPLv2+).  The SSL
libraries in rules/primus/files are from the OpenSSL Project and are under
Apache License Version 2.0.

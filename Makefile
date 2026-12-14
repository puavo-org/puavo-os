# Environment
PUAVO_BUILD_DIR		?= /home
PUAVO_IMAGES		?= $(PUAVO_BUILD_DIR)/puavo-os-images
PUAVO_ROOTFS		?= $(PUAVO_BUILD_DIR)/imagebuilds
PUAVO_SQUID_CACHE_DIR	?= $(PUAVO_BUILD_DIR)/var_spool_squid

# Public, configurable variables
all_image_classes       := allinone exam hsm
debootstrap_mirror	:= http://httpredir.debian.org/debian/
debootstrap_suite	:= trixie
default_image_class	:= allinone
hsm_debs_builder	:= allinone
image_dir		:= $(PUAVO_IMAGES)
mirror_dir		:= $(image_dir)/mirror
mode                    := production
topdomain               := puavo.org
remote_devel_mirror     := cdn.$(topdomain)
remote_prod_mirror      := cdn.$(topdomain)
release_name            :=
rootfs_dir_base         := $(PUAVO_ROOTFS)
target_arch             := amd64
timesync                ?= no
upload_codename         := $(debootstrap_suite)
upload_dir              :=
upload_login            :=
upload_pkgregex         :=
upload_server           :=

export PATH := $(CURDIR)/parts/devscripts/bin:$(CURDIR)/parts/ltsp/puavo-install:$(PATH)

include defaults.mk
-include local_defaults.mk

ifeq "$(remote_mirror)" ""
  ifeq "$(mode)" "development"
    remote_mirror	:= $(remote_devel_mirror)
  else
    remote_mirror	:= $(remote_prod_mirror)
  endif
endif

ifeq "$(images_urlbase)" ""
  images_urlbase	:= https://$(remote_mirror)
endif

ifeq "$(install_image_dir)" ""
  install_image_dir     := $(image_dir)/install
endif

_release_rootfs_dir := $(rootfs_dir)
ifeq "$(rootfs_dir)" ""
  ifeq "$(image_class)" ""
    rootfs_dir  := $(rootfs_dir_base)/$(default_image_class)
  else
    rootfs_dir  := $(rootfs_dir_base)/$(image_class)
  endif
endif

_adm_user	:= puavo-os
_adm_group	:= puavo-os
_adm_uid	:= 1000
_adm_gid	:= 1000

ifeq "$(image_class)" ""
  image_class := $(shell cat "$(rootfs_dir)/etc/puavo-image/class" 2>/dev/null)
endif
ifeq "$(image_class)" ""
  image_class := $(shell cat /etc/puavo-image/class 2>/dev/null)
endif
ifeq "$(image_class)" ""
  image_class := $(default_image_class)
endif
ifeq "$(image_class)" ""
  $(error can not determine image class)
endif

_repo_name   := $(shell basename $(shell git rev-parse --show-toplevel))
_image_name  := $(_repo_name)-$(image_class)-$(debootstrap_suite)-$(shell date -u +%Y-%m-%d-%H%M%S)-${target_arch}
_image_file  := $(_image_name).img

# needed by linux build to prepare debian-directory
_pkgbuild_dependencies := kernel-wedge,python3-dacite,python3-jinja2,python3-pydantic,python3-toml,quilt

_debootstrap_packages  := apt-utils,equivs,git,jq,locales,lsb-release,make,puppet,puppet-module-puppetlabs-sshkeys-core,python3-debian,python3-requests,sudo,wget

_builder_for = $(or $($(1)_debs_builder),$(1))
_debs_builder := $(call _builder_for,$(image_class))

ifeq "$(_rootfs_role)" "builder"
  _debootstrap_packages := $(_debootstrap_packages),$(_pkgbuild_dependencies)
endif

_cache_configured := $(shell grep -qs puavo-os /etc/squid/squid.conf \
			 && echo true || echo false)
ifdef PUAVO_CACHE_PROXY
  _proxy_address := ${PUAVO_CACHE_PROXY}
else ifeq ($(_cache_configured),true)
  _proxy_address := 127.0.0.1:3128
endif
ifdef _proxy_address
_proxywrap_cmd := $(CURDIR)/.aux/proxywrap --with-proxy $(_proxy_address)
else
_proxywrap_cmd := $(CURDIR)/.aux/proxywrap
endif
_machine := $(notdir $(rootfs_dir))-$(shell tr -dc A-Za-z0-9 < /dev/urandom | head -c8)

_sudo := sudo $(_proxywrap_cmd)
export image_class _sudo

_builder := sudo unshare --mount --uts --root "$(rootfs_dir)" \
              /puavo-os/.aux/exec-in-container "$(_proxy_address)" \
              "$(_machine)" "$(_adm_user)"

# Container makes run behind sudo, outside the host make jobserver.
_container_make = $(_builder) $(MAKE) -C '/puavo-os'

_image_targets := $(all_image_classes:%=build-%-image)
.PHONY: build-all-images
build-all-images: $(_image_targets)

.PHONY: build
.NOTPARALLEL: build
build: build-debs-ports build-debs-parts

.PHONY: build-debs-cloud
build-debs-cloud:
	$(_sudo) apt-get -y install devscripts
	$(MAKE) -C debs cloud-builddeps
	env DEB_BUILD_OPTIONS=nocheck $(MAKE) -C debs cloud

.PHONY: build-debs-extraports
build-debs-extraports:
	$(_sudo) apt-get -y install devscripts
	$(MAKE) -C debs extraports-builddeps
	env DEB_BUILD_OPTIONS=nocheck $(MAKE) -C debs extraports

.PHONY: build-debs-parts
build-debs-parts:
	$(_sudo) apt-get -y install devscripts
	$(MAKE) -C debs parts-builddeps
	$(MAKE) -C debs parts

.PHONY: build-debs-ports
build-debs-ports:
	$(_sudo) apt-get -y install devscripts
	$(MAKE) -C debs ports-builddeps
	env DEB_BUILD_OPTIONS=nocheck $(MAKE) -C debs ports

# mainly for development use
.PHONY: build-parts
build-parts:
	$(MAKE) -C parts

.PHONY: install
install: install-parts
	$(MAKE) apply-rules

# mainly for development use
.PHONY: install-parts
install-parts: /etc/puavo-image/class
	$(_sudo) $(MAKE) -C parts install prefix=/usr sysconfdir=/etc

.PHONY: help
help:
	@echo 'Puavo OS Build System'
	@echo
	@echo 'Targets:'
	@echo '    [build]              build all'
	@echo '    apply-rules          apply all Puppet rules'
	@echo '    build-all-images     build all images (the default target)'
	@echo '    build-$${class}-image build image for class $${class}'
	@echo '    build-debs-cloud     build Puavo OS (cloud) Debian packages'
	@echo '    build-debs-parts     build Puavo OS Debian packages'
	@echo '    build-debs-ports     build all external Debian packages'
	@echo '    build-image          build image for the default class'
	@echo '    build-parts          build all parts'
	@echo '    builder-update       build Debian packages in the builder rootfs'
	@echo '    check-buildhost      check image build prerequisites without sudo'
	@echo '    clean                clean debs and parts'
	@echo '    secure-boot-config   generate PK, KEK, db and dbx certificates'
	@echo '    help                 display this help and exit'
	@echo '    install              install all'
	@echo '    install-parts        install all parts'
	@echo '    rdiffs               make rdiffs for images (uses "rdiff_targets"-variable)'
	@echo '    rootfs-debootstrap   build Puavo OS rootfs from scratch'
	@echo '    rootfs-image         pack rootfs to a squashfs image'
	@echo '    rootfs-install-image make rootfs-image with installation images'
	@echo '    rootfs-shell         spawn shell from Puavo OS rootfs'
	@echo '    rootfs-sync-debs     sync Puavo OS rootfs debs with its builder'
	@echo '    rootfs-sync-repo     sync Puavo OS rootfs repo with the current repo'
	@echo '    rootfs-update        update Puavo OS rootfs'
	@echo '    setup-buildhost      install build tools on this host'
	@echo '    setup-squid          install and configure a local cache (optional)'
	@echo '    setup-openqa         setup OpenQA on this host'
	@echo '    setup-wim            setup wim images dir (optional)'
	@echo '    update               update Puavo OS localhost'
	@echo '    upload-debs          upload debs to remote archive'
	@echo
	@echo 'Variables:'
	@echo '    PUAVO_BUILD_DIR      build directory [$(PUAVO_BUILD_DIR)]'
	@echo '    PUAVO_CACHE_PROXY    existing cache proxy (host:port)'
	@echo '    debootstrap_mirror   debootstrap mirror [$(debootstrap_mirror)]'
	@echo '    hsm_debs_builder     package builder for hsm [$(hsm_debs_builder)]'
	@echo '    image_dir            directory for images [$(image_dir)]'
	@echo '    install_image_dir    directory for install images [$(install_image_dir)]'
	@echo '    images_urlbase       Prefix for image urls (https://...)'
	@echo '    mirror_dir           Mirror directory (for images and rdiffs)'
	@echo '    rootfs_dir           Puavo OS rootfs directory [$(rootfs_dir)]'
	@echo '    timesync             set to yes to sync the host clock before builds [$(timesync)]'

ifneq ($(filter rootfs-debootstrap,$(MAKECMDGOALS)),)
$(rootfs_dir): rootfs-debootstrap
else ifeq "$(_rootfs_role)" "builder"
$(rootfs_dir):
	$(MAKE) rootfs-debootstrap
else
$(rootfs_dir):
	@echo ERROR: rootfs does not exist, make rootfs-debootstrap first >&2
	@false
endif

.PHONY: rootfs-debootstrap
rootfs-debootstrap: check-rootfs-host
	@[ ! -e '$(rootfs_dir)' ] || \
		{ echo ERROR: rootfs directory '$(rootfs_dir)' already exists >&2; false; }
	$(_sudo) mkdir -p '$(dir $(rootfs_dir))'
	$(_sudo) debootstrap					\
		--arch='$(target_arch)'				\
		--include='$(_debootstrap_packages)'	        \
		--components=main,contrib,non-free		\
		--variant=minbase                               \
		'$(debootstrap_suite)'				\
		'$(rootfs_dir).tmp' '$(debootstrap_mirror)'

	$(_sudo) git clone . '$(rootfs_dir).tmp/puavo-os'

	$(_sudo) ln -s '/puavo-os/.aux/policy-rc.d' \
		'$(rootfs_dir).tmp/usr/sbin/policy-rc.d'

	$(_sudo) mkdir -p '$(rootfs_dir).tmp/etc/puavo'
	$(_sudo) sh -c \
	  'printf "%s\n" "$(topdomain)" > $(rootfs_dir).tmp/etc/puavo/topdomain'

	$(_sudo) mkdir -p '$(rootfs_dir).tmp/etc/puavo-image'
	$(_sudo) sh -c \
	  'printf "%s\n" "$(image_class)" > $(rootfs_dir).tmp/etc/puavo-image/class'

	$(_sudo) .aux/create-adm-user '$(rootfs_dir).tmp' '/puavo-os' \
	    '$(_adm_user)' '$(_adm_group)' '$(_adm_uid)' '$(_adm_gid)'

	$(_sudo) mv '$(rootfs_dir).tmp' '$(rootfs_dir)'

$(image_dir):
	$(_sudo) mkdir -p '$(image_dir)'

$(install_image_dir):
	$(_sudo) mkdir -p '$(install_image_dir)'

.PHONY: update-mime-database
update-mime-database:
	$(_sudo) /usr/lib/puavo-ltsp-client/update-mime-database --force

.PHONY: rootfs-image
rootfs-image: check-buildhost \
    $(filter rootfs-debootstrap rootfs-sync-repo rootfs-sync-debs rootfs-update,\
        $(MAKECMDGOALS))
	./.aux/run-with-signing-pin $(MAKE) _image_file='$(_image_file)' rootfs-image-locked

# Using -comp lzo instead of gzip, because we prefer to optimize decompression
# speed for faster boots, even though image sizes are slightly bigger than with
# gzip.  Especially on some hosts the decompression stage of kernel/initrd is
# very slow when gzip is used, apparently because CPUs are not in normal
# performance mode quite yet.
# Using -no-sparse to workaround bug
# https://bugs.debian.org/cgi-bin/bugreport.cgi?bug=869771.
# May be removed only when sure that grub has been updated on all hosts
# updating to images made with this.
.PHONY: rootfs-image-locked
rootfs-image-locked: check-buildhost $(rootfs_dir) $(image_dir)
	$(_container_make) prepare-for-squashfs
	$(_sudo) rsync -a '$(rootfs_dir)/var/cache/' \
	    '$(rootfs_dir).var_cache_backup/'
	$(_sudo) .aux/set-image-release '$(rootfs_dir)' \
	    '$(_image_file)' '$(release_name)'
	$(_sudo) .aux/check-secure-boot-database \
	    'rules/secure_boot/files/db' \
	    '$(rootfs_dir)/etc/puavo-secure-boot/db.esl'
	$(_sudo) .aux/create-uki-files '$(rootfs_dir)/boot' \
	    '$(rootfs_dir)/puavo-os/config/' '$(image_class)' '$(_image_file)'
	$(_sudo) .aux/sign-bootloaders '$(rootfs_dir)' '$(rootfs_dir)/puavo-os/config/boot/'
	$(MAKE) verify-boot-components
	$(_sudo) .aux/create-image-grubenv '$(rootfs_dir)' '$(release_name)'
	$(_sudo) mksquashfs '$(rootfs_dir)' '$(image_dir)/$(_image_file).tmp' \
		-noappend -no-recovery -no-sparse -wildcards -comp lzo            \
		-ef config/squashfs_exclude_list                                  \
		|| { rm -f '$(image_dir)/$(_image_file).tmp'; false; }
	$(_sudo) .aux/append-image-verity-data '$(image_dir)/$(_image_file).tmp' \
		'$(rootfs_dir)/puavo-os/.module-signing-key.pem'                     \
		|| { rm -f '$(image_dir)/$(_image_file).tmp'; false; }
	$(_sudo) mv '$(image_dir)/$(_image_file).tmp' '$(image_dir)/$(_image_file)'
	@echo Built '$(image_dir)/$(_image_file)' successfully.

.PHONY: verify-boot-components
verify-boot-components: $(rootfs_dir)
	$(_sudo) .aux/verify-boot-components --rootfs '$(rootfs_dir)' \
	    --key-directory '$(rootfs_dir)/puavo-os/config/boot' \
	    --manifest '$(rootfs_dir)/puavo-os/config/boot/manifest.json'

.PHONY: prepare-for-squashfs
prepare-for-squashfs:
	$(_sudo) updatedb
	$(_sudo) /usr/lib/puavo-pkg/update-mime-database

# this target requires that this host is running a puavo-os system
.PHONY: rootfs-install-image
rootfs-install-image: rootfs-image $(install_image_dir)
	puavo-make-install-disk --source-image '$(image_dir)/$(_image_file)' \
	    --target-image '$(install_image_dir)/install-$(_image_file)' \
	    --with-vdi

.PHONY: rootfs-shell
rootfs-shell: check-rootfs-host $(rootfs_dir)
	$(_builder) sh -c 'cd ~ && exec bash'

.PHONY: rootfs-sync-repo
rootfs-sync-repo: check-rootfs-host $(rootfs_dir)
	$(_sudo) rsync "--chown=$(_adm_uid):$(_adm_gid)" --chmod=Dg+s,ug+w \
	    -glopr --delete --exclude /debs/.archive --exclude /debs/.workdir \
	    --exclude /.module-signing-key.pem \
	    --filter='risk /.aux/***' --filter='risk /cloud/***' \
	    --filter='risk /config/***' --filter='risk /debs/***' \
	    --filter='risk /parts/***' --filter='risk /rules/***' \
	    --filter='risk /tests/***' --filter='protect *' \
	    . '$(rootfs_dir)/puavo-os/'

.PHONY: rootfs-update rootfs-update-synced rootfs-sync-debs builder-update
rootfs-update: rootfs-sync-debs
rootfs-update rootfs-update-synced: rootfs-sync-repo
	$(_container_make) update

rootfs-sync-debs: builder-update
builder-update: update-builder-$(_debs_builder)

# Keep the writer lock until every consumer has its archive and signing key.
_snapshots := $(addsuffix /puavo-os/debs/.archive,$(_snapshot_dirs))
.PHONY: builder-update-locked build-archive-locked $(_snapshots)
builder-update-locked: build-archive-locked $(_snapshots)

build-archive-locked: rootfs-sync-repo
	$(_container_make) build-archive

$(_snapshots): %/puavo-os/debs/.archive: build-archive-locked
	$(_sudo) rsync -a --delete \
	    --link-dest='$(rootfs_dir)/puavo-os/debs/.archive/' \
	    '$(rootfs_dir)/puavo-os/debs/.archive/' '$@/'
	$(_sudo) sh -c \
	    '[ ! -e "$$1" ] || install -m 600 -o "$$3" -g "$$4" "$$1" "$$2"' - \
	    '$(rootfs_dir)/puavo-os/.module-signing-key.pem' \
	    '$*/puavo-os/.module-signing-key.pem' \
	    '$(_adm_uid)' '$(_adm_gid)'

.PHONY: check-rootfs-host
check-rootfs-host:
	@.aux/check-buildhost rootfs '$(rootfs_dir_base)' '$(rootfs_dir)'

.PHONY: check-buildhost
check-buildhost:
	@.aux/check-buildhost image '$(rootfs_dir_base)' '$(rootfs_dir)' \
	    '$(image_dir)' '$(install_image_dir)'

.PHONY: setup-buildhost
setup-buildhost:
	sudo .aux/setup-buildhost

.PHONY: setup-squid
setup-squid:
	sudo .aux/setup-squid '$(abspath $(PUAVO_SQUID_CACHE_DIR))'

.PHONY: setup-openqa
setup-openqa:
	(cd tests/openqa && $(MAKE) setup-openqa-full)

.PHONY: setup-wim
setup-wim:
	sudo install -o puavo-os -g puavo-os -m 775 -d /srv/wim-images \
	    /srv/wim-images/images
	sudo install -o puavo-os -g puavo-os -m 644 .aux/Makefile.wim-images \
	    /srv/wim-images/Makefile
	sudo install -o puavo-os -g puavo-os -m 755 .aux/write-wim-json \
	    /srv/wim-images/write-wim-json

.PHONY: secure-boot-config
secure-boot-config:
	.aux/generate-secure-boot-certificates

/etc/puavo-conf/image.json: config/puavo_conf/$(image_class).json
	$(_sudo) mkdir -p $(@D)
	$(_sudo) cp $< $@

/etc/puavo-conf/rootca.pem: config/rootca
	$(_sudo) mkdir -p $(@D)
	@if $(_sudo) sh -c 'cat $</*.pem > $@' 2>/dev/null; then \
	  echo 'Created/updated $@'; \
        else \
	  echo 'Could not create $@, do you have any certificates in $< ?' >&2; \
          $(_sudo) rm -f $@; \
	  exit 1; \
	fi

.PHONY: install-pcr-public-keys
install-pcr-public-keys:
	$(_sudo) install -D -o root -g root -m 644 -t /etc/puavo-conf/ \
	    config/boot/slab/verifier/uki/tpm2-pcr-public-key*.pem \

.PHONY: install-secure-boot-certificates
install-secure-boot-certificates:
	$(_sudo) install -D -o root -g root -m 644 -t /etc/puavo-conf/ \
	    config/boot/slab/verifier/uki/keys/secure-boot*.der

.PHONY: build-archive
build-archive: prepare
	$(MAKE) -C debs refresh-apt
	$(_sudo) apt-get dist-upgrade -V -y			\
		-o Dpkg::Options::="--force-confdef"	\
		-o Dpkg::Options::="--force-confold"
	$(MAKE) build

.PHONY: update
update: prepare install-pcr-public-keys install-secure-boot-certificates /etc/puavo-conf/image.json /etc/puavo-conf/rootca.pem
	$(_sudo) apt-get update
	$(_sudo) apt-get dist-upgrade -V -y			\
		-o Dpkg::Options::="--force-confdef"	\
		-o Dpkg::Options::="--force-confold"

	$(MAKE) apply-rules

	# clean up some cruft from images
	$(_sudo) apt-get -y autoremove

	$(_sudo) puavo-pkg gc-installations
	$(_sudo) puavo-pkg gc-upstream-packs

	$(_sudo) .aux/update-initrd
	$(_sudo) systemd-sysusers

	# do one more fixup because autoremove might mess up some things
	$(MAKE) apply-rules

.PHONY: prepare
prepare:
	$(MAKE) -C debs prepare
	$(_sudo) env 'FACTER_localmirror=$(CURDIR)/debs/.archive' \
	    'FACTER_puavoimage_class=$(image_class)' \
	    'FACTER_puavoruleset=prepare' .aux/apply-rules

.PHONY: upload-debs
upload-debs:
	dput puavo debs/.archive/pool/*/*.changes

.PHONY: apply-rules
apply-rules: /etc/puavo-image/class
	$(_sudo) .aux/setup-debconf
	$(_sudo) env 'FACTER_localmirror=$(CURDIR)/debs/.archive' \
	    'FACTER_puavoimage_class=$(image_class)' \
	    'FACTER_puavoruleset=$(image_class)' \
	    .aux/apply-rules

.PHONY: rdiffs
rdiffs: $(image_dir) $(mirror_dir)
	$(_sudo) rake -j 4 -mf .aux/make-rdiffs.rake image_dir="$(image_dir)" \
		images_json_path="config/images/$(debootstrap_suite).json" \
		images_urlbase="$(images_urlbase)" \
		mirror_dir="$(mirror_dir)" mode="$(mode)" $(rdiff_targets)

.PHONY: exam-image
exam-image:
	sudo env PATH="${PATH}" .aux/make-exam-disk "${SOURCE_IMAGE}" "${TARGET_IMAGE}"

.PHONY: clean
clean:
	$(MAKE) -C debs clean
	$(MAKE) -C parts clean

$(mirror_dir):
	$(_sudo) mkdir -p '$(mirror_dir)'

# only for development to prevent mistakes
ifeq "$(mode)" "development"
.PHONY: update-mirror
update-mirror: rdiffs $(mirror_dir)
	rsync -av --progress $(mirror_dir)/ $(remote_mirror):/images/
endif

.PHONY: build-image
build-image: build-${default_image_class}-image

.PHONY: check-all-release-names
check-all-release-names: $(patsubst %,check-%-release-name,$(all_image_classes))

.PHONY: $(patsubst %,check-%-release-name,$(all_image_classes))
$(patsubst %,check-%-release-name,$(all_image_classes)):
	@if [ -z "$($(patsubst check-%-release-name,%,$@)_release_name)" ]; \
	then \
	    echo "set $(patsubst check-%-release-name,%,$@)_release_name for release builds:" >&2; \
            echo "    make $(patsubst check-%-release-name,%,$@)_release_name=YOURRELEASE ..." >&2; \
	    exit 1; \
	fi

# Only attach snapshots for the requested images to each shared builder.
_goals := $(or $(MAKECMDGOALS),build-all-images)
ifneq ($(filter build-all-images,$(_goals)),)
  _classes := $(all_image_classes)
else
  _requested := $(patsubst build-image,build-$(default_image_class)-image,$(_goals))
  _classes := $(sort $(patsubst build-%-image,%,\
                         $(filter $(_image_targets),$(_requested))))
endif

ifneq ($(and $(_release_rootfs_dir),$(word 2,$(_classes))),)
  $(error Use rootfs_dir_base instead of rootfs_dir for multiple images)
endif

_consumers = $(foreach class,$(_classes),\
    $(if $(filter $(1),$(call _builder_for,$(class))),$(class)))
_builders := $(sort $(_debs_builder) $(foreach class,$(_classes),\
    $(call _builder_for,$(class))))

# Recursive recipes run under make -n, but the lock directory is not created.
ifeq (,$(findstring n,$(firstword -$(MAKEFLAGS))))
  _lock_builder = flock '$(rootfs_dir_base)/.builder-$*.lock'
endif

# A standalone update snapshots into the selected, already existing rootfs.
ifneq ($(filter rootfs-update rootfs-sync-debs,$(MAKECMDGOALS)),)
update-builder-$(_debs_builder): $(rootfs_dir)
update-builder-$(_debs_builder): _standalone_rootfs := $(rootfs_dir)
endif

ifeq "$(MAKELEVEL):$(timesync)" "0:yes"
.PHONY: sync-time
rootfs-debootstrap rootfs-update-synced release-builds: sync-time
$(_classes:%=bootstrap-%) $(_builders:%=update-builder-%): sync-time
sync-time:
	sudo ntpdig -S 0.debian.pool.ntp.org
endif

.PHONY: $(_classes:%=bootstrap-%) $(_classes:%=update-%-rootfs) $(_image_targets)
$(_classes:%=bootstrap-%): bootstrap-%: check-buildhost \
    $(_classes:%=check-%-release-name)
	$(MAKE) image_class='$*' rootfs-debootstrap

.SECONDEXPANSION:
.PHONY: $(_builders:%=update-builder-%)
$(_builders:%=update-builder-%): update-builder-%: check-rootfs-host \
    $$(addprefix bootstrap-,$$(call _consumers,$$*))
	$(_sudo) mkdir -p '$(rootfs_dir_base)/.builder-$*.lock'
	$(_lock_builder) $(MAKE) _rootfs_role=builder image_class='$*' \
	    rootfs_dir='$(abspath $(rootfs_dir_base)/builder-$*)' \
	    _snapshot_dirs='$(sort $(_destinations))' builder-update-locked

_destinations = $(_standalone_rootfs) $(foreach class,$(call _consumers,$*),\
    $(or $(_release_rootfs_dir),$(rootfs_dir_base)/$(class)))

$(_classes:%=update-%-rootfs): update-%-rootfs: \
    update-builder-$$(call _builder_for,$$*)
	$(MAKE) image_class='$*' release_name='$($*_release_name)' rootfs-update-synced

$(_image_targets): build-%-image: update-%-rootfs
	$(MAKE) image_class='$*' release_name='$($*_release_name)' rootfs-install-image

.PHONY: release-builds
release-builds:
	sudo -E rootfs_dir_base=$(rootfs_dir_base) \
	    .aux/release-builds $(all_image_classes)

/etc/puavo-image/class:
	@echo ERROR: localhost is not Puavo OS system >&2
	@false

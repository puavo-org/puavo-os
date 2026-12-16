# Builds the recovery environment as an unsigned UKI: the default kernel of
# the system and an initrd that dracut makes from the interface of the tree
# and the programs of the system, with the dracut module of the boot trust
# manager that the images have.

INTERFACE_DIRECTORY = ../interface

# Cargo features of the interface. A debug build has a root shell on the
# second console, marks every screen and gets a UKI name of its own.
INTERFACE_FEATURES =
# The values of the product: RECOVERY_SUPPORT_ADDRESSES, the addresses of
# the support sites, and RECOVERY_KEYMAP, the keyboard layout.
include configuration.mk
# The default kernel of the system.
KERNEL_VERSION = $(patsubst /boot/vmlinuz-%,%,$(realpath /boot/vmlinuz))

BUILD_DIRECTORY = $(CURDIR)/build
CARGO_TARGET_DIRECTORY = $(BUILD_DIRECTORY)/target
# dracut finds its modules only beside itself, so the build has a copy of
# its directory with links, and the module of the environment added. The
# configuration of the system does not apply.
DRACUT_DIRECTORY = $(BUILD_DIRECTORY)/dracut
DRACUT_CONFIGURATION_DIRECTORY = $(BUILD_DIRECTORY)/dracut.conf.d
DRACUT_MODULE = 95puavo-recovery-environment

# Where a package has the UKI.
UKI_DIRECTORY = usr/lib/puavo-recovery-environment

INITRD = build/initrd.img
UKI_SUFFIX = $(foreach feature,$(INTERFACE_FEATURES),-$(feature))
UKI = build/recovery$(UKI_SUFFIX).efi
DEBUG_SHELL_OPTION = systemd.debug_shell=/dev/tty2
# The start does not wait for the TPM, which only the repair uses.
COMMAND_LINE = quiet loglevel=3 fbcon=font:TER16x32 lockdown=confidentiality \
	systemd.tpm2_wait=false \
	$(if $(filter debug,$(INTERFACE_FEATURES)),$(DEBUG_SHELL_OPTION))

.PHONY: all
all: $(UKI)

.PHONY: programs
programs:
	# The support addresses are compiled into the interface.
	cd $(INTERFACE_DIRECTORY) && \
		RECOVERY_SUPPORT_ADDRESSES='$(RECOVERY_SUPPORT_ADDRESSES)' \
		CARGO_TARGET_DIR=$(CARGO_TARGET_DIRECTORY) \
		cargo build --release --locked --features '$(INTERFACE_FEATURES)'

$(INITRD): programs
	# dracut finds its modules only beside itself, so it runs from a copy of
	# its directory made of links, with the module of the environment added.
	rm --recursive --force build/dracut
	cp --recursive --symbolic-link /usr/lib/dracut $(DRACUT_DIRECTORY)
	# dracut gives every file the time of its own functions file. The link
	# takes the time of the original, so every build gives the files the
	# same time.
	touch --no-dereference --reference=/usr/lib/dracut/dracut-functions.sh \
		$(DRACUT_DIRECTORY)/dracut-functions.sh
	ln --symbolic $(CURDIR)/$(DRACUT_MODULE) $(DRACUT_DIRECTORY)/modules.d/
	mkdir --parents $(DRACUT_CONFIGURATION_DIRECTORY)
	# Only the module of the environment and what it depends on, without the
	# configuration of the system, so the initrd is the same on every host.
	dracutbasedir=$(DRACUT_DIRECTORY) \
		RECOVERY_INTERFACE=$(CARGO_TARGET_DIRECTORY)/release/recovery-interface \
		RECOVERY_KEYMAP=$(RECOVERY_KEYMAP) \
		dracut --force --no-hostonly --no-early-microcode --reproducible \
		--zstd --conf /dev/null --confdir $(DRACUT_CONFIGURATION_DIRECTORY) \
		--modules $(patsubst 95%,%,$(DRACUT_MODULE)) \
		--kver $(KERNEL_VERSION) $@

# One file with the kernel, the initrd and the command line, which the
# signing covers as a whole.
$(UKI): $(INITRD)
	ukify build --linux=/boot/vmlinuz-$(KERNEL_VERSION) --initrd=$< \
		--uname=$(KERNEL_VERSION) --cmdline='$(COMMAND_LINE)' --output=$@

.PHONY: install
install:
	install -D --mode=0644 $(UKI) $(DESTDIR)/$(UKI_DIRECTORY)/$(notdir $(UKI))

.PHONY: clean
clean:
	rm --recursive --force build

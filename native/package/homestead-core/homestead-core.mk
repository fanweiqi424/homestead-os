################################################################################
# homestead-core
################################################################################
HOMESTEAD_CORE_VERSION = 0.1.0
HOMESTEAD_CORE_DIR_BASE = $(BR2_EXTERNAL_HOMESTEAD_PATH)/package/homestead-core
HOMESTEAD_CORE_SITE = $(HOMESTEAD_CORE_DIR_BASE)/src
HOMESTEAD_CORE_SITE_METHOD = local
HOMESTEAD_CORE_LICENSE = Not specified
HOMESTEAD_CORE_DEPENDENCIES = homestead-hardware host-rustc host-openssl openssl kmod libcurl libseccomp \
	cryptsetup e2fsprogs nftables iproute2
HOMESTEAD_CORE_RELEASE = $(@D)/target/$(RUSTC_TARGET_NAME)/release

define HOMESTEAD_CORE_USERS
	hsworkspace -1 hsworkspace -1 * - /bin/false - Homestead workspace tools
	hshuman -1 hshuman -1 * - /bin/false - Homestead owner data
endef

define HOMESTEAD_CORE_BUILD_CMDS
	$(TARGET_CC) $(TARGET_CFLAGS) -std=c11 -D_GNU_SOURCE -Wall -Wextra -Werror \
		$(HOMESTEAD_CORE_DIR_BASE)/qa-provider.c -o $(@D)/qa-provider $(TARGET_LDFLAGS) -lssl -lcrypto
	/usr/bin/python3 $(HOMESTEAD_CORE_DIR_BASE)/vendor.py $(DL_DIR) $(@D)
	cd $(@D) && $(TARGET_MAKE_ENV) CARGO_HOME=$(@D)/cargo-home \
		CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=$(TARGET_CROSS)gcc \
		RUSTFLAGS="-C link-arg=-Wl,-z,relro,-z,now -D warnings" \
		$(HOST_DIR)/bin/cargo build --release --locked --offline --target $(RUSTC_TARGET_NAME)
endef

define HOMESTEAD_CORE_INSTALL_TARGET_CMDS
	$(INSTALL) -D -m 0755 $(HOMESTEAD_CORE_RELEASE)/homestead-core $(TARGET_DIR)/usr/bin/homestead-core
	$(INSTALL) -D -m 0755 $(HOMESTEAD_CORE_RELEASE)/homestead-broker $(TARGET_DIR)/usr/bin/homestead-broker
	$(INSTALL) -D -m 0755 $(HOMESTEAD_CORE_RELEASE)/homestead-security $(TARGET_DIR)/usr/bin/homestead-security
	$(INSTALL) -D -m 0755 $(HOMESTEAD_CORE_RELEASE)/homestead-tool $(TARGET_DIR)/usr/libexec/homestead-tool
	$(INSTALL) -D -m 0755 $(HOMESTEAD_CORE_RELEASE)/homestead-pilot $(TARGET_DIR)/usr/libexec/homestead-pilot
	$(INSTALL) -d -m 0755 $(TARGET_DIR)/etc/homestead
	$(INSTALL) -d -m 0755 $(TARGET_DIR)/usr/lib/firmware/updates
	ln -sfn /var/lib/homestead/current/tree/firmware $(TARGET_DIR)/usr/lib/firmware/updates/homestead
	PATH="$(HOST_DIR)/bin:$(BR_PATH)" /usr/bin/python3 $(HOMESTEAD_CORE_DIR_BASE)/assemble.py \
		$(TARGET_DIR) $(@D) $(HOMESTEAD_CORE_RELEASE) "$(HOMESTEAD_TRUST_DIR)"
endef

define HOMESTEAD_CORE_INSTALL_INIT_SYSTEMD
	$(INSTALL) -D -m 0644 $(HOMESTEAD_CORE_DIR_BASE)/homestead-offline-firewall.service \
		$(TARGET_DIR)/usr/lib/systemd/system/homestead-offline-firewall.service
	$(INSTALL) -D -m 0644 $(HOMESTEAD_CORE_DIR_BASE)/homestead-broker@.service \
		$(TARGET_DIR)/usr/lib/systemd/system/homestead-broker@.service
	$(INSTALL) -D -m 0644 $(HOMESTEAD_CORE_DIR_BASE)/workspace.conf \
		$(TARGET_DIR)/usr/lib/tmpfiles.d/homestead-workspace.conf
	$(INSTALL) -D -m 0644 $(HOMESTEAD_CORE_DIR_BASE)/homestead-core.service \
		$(TARGET_DIR)/usr/lib/systemd/system/homestead-core.service
	$(INSTALL) -D -m 0644 $(HOMESTEAD_CORE_DIR_BASE)/homestead-managed@.service \
		$(TARGET_DIR)/usr/lib/systemd/system/homestead-managed@.service
	$(INSTALL) -d -m 0755 $(TARGET_DIR)/etc/systemd/system/multi-user.target.wants
	ln -sfn /usr/lib/systemd/system/homestead-core.service \
		$(TARGET_DIR)/etc/systemd/system/multi-user.target.wants/homestead-core.service
endef

# Keep native ip route and read-only smartctl. Their upstream packages
# also install an interpreter wrapper and continuous monitoring by default.
# Finalize only the isolated Core target, before applying owner overlays.
ifeq ($(BR2_PACKAGE_HOMESTEAD_CORE),y)
ifneq ($(BR2_PACKAGE_PYTHON3),y)
define HOMESTEAD_CORE_MINIMAL_TARGET
	$(RM) $(TARGET_DIR)/usr/lib/libstdc++.so.6.0.32-gdb.py \
		$(TARGET_DIR)/usr/sbin/routel $(TARGET_DIR)/usr/sbin/smartd \
		$(TARGET_DIR)/usr/lib/systemd/system/smartd.service
	for file in smartd.conf smartd_warning.sh; do \
		if cmp -s $(TARGET_DIR)/etc/$$file $(SMARTMONTOOLS_DIR)/$$file; then \
			$(RM) $(TARGET_DIR)/etc/$$file; \
		fi; \
	done
endef
TARGET_FINALIZE_HOOKS += HOMESTEAD_CORE_MINIMAL_TARGET
endif
endif

$(eval $(generic-package))

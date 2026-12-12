################################################################################
# homestead-core
################################################################################
HOMESTEAD_CORE_VERSION = 0.1.0
HOMESTEAD_CORE_DIR_BASE = $(BR2_EXTERNAL_HOMESTEAD_PATH)/package/homestead-core
HOMESTEAD_CORE_SITE = $(HOMESTEAD_CORE_DIR_BASE)/src
HOMESTEAD_CORE_SITE_METHOD = local
HOMESTEAD_CORE_LICENSE = Not specified
HOMESTEAD_CORE_DEPENDENCIES = homestead-hardware host-rustc host-openssl openssl kmod
HOMESTEAD_CORE_RELEASE = $(@D)/target/$(RUSTC_TARGET_NAME)/release

define HOMESTEAD_CORE_BUILD_CMDS
	/usr/bin/python3 $(HOMESTEAD_CORE_DIR_BASE)/vendor.py $(DL_DIR) $(@D)
	cd $(@D) && $(TARGET_MAKE_ENV) CARGO_HOME=$(@D)/cargo-home \
		CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=$(TARGET_CROSS)gcc \
		RUSTFLAGS="-C link-arg=-Wl,-z,relro,-z,now -D warnings" \
		$(HOST_DIR)/bin/cargo build --release --locked --offline --target $(RUSTC_TARGET_NAME)
endef

define HOMESTEAD_CORE_INSTALL_TARGET_CMDS
	$(INSTALL) -D -m 0755 $(HOMESTEAD_CORE_RELEASE)/homestead-core $(TARGET_DIR)/usr/bin/homestead-core
	$(INSTALL) -d -m 0755 $(TARGET_DIR)/etc/homestead
	$(INSTALL) -d -m 0755 $(TARGET_DIR)/usr/lib/firmware/updates
	ln -sfn /var/lib/homestead/current/tree/firmware $(TARGET_DIR)/usr/lib/firmware/updates/homestead
	PATH="$(HOST_DIR)/bin:$(BR_PATH)" /usr/bin/python3 $(HOMESTEAD_CORE_DIR_BASE)/assemble.py \
		$(TARGET_DIR) $(@D) $(HOMESTEAD_CORE_RELEASE) "$(HOMESTEAD_TRUST_DIR)"
endef

define HOMESTEAD_CORE_INSTALL_INIT_SYSTEMD
	$(INSTALL) -D -m 0644 $(HOMESTEAD_CORE_DIR_BASE)/homestead-core.service \
		$(TARGET_DIR)/usr/lib/systemd/system/homestead-core.service
	$(INSTALL) -D -m 0644 $(HOMESTEAD_CORE_DIR_BASE)/homestead-managed@.service \
		$(TARGET_DIR)/usr/lib/systemd/system/homestead-managed@.service
	$(INSTALL) -d -m 0755 $(TARGET_DIR)/etc/systemd/system/multi-user.target.wants
	ln -sfn /usr/lib/systemd/system/homestead-core.service \
		$(TARGET_DIR)/etc/systemd/system/multi-user.target.wants/homestead-core.service
endef

$(eval $(generic-package))

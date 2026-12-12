################################################################################
# homestead-hardware
################################################################################
HOMESTEAD_HARDWARE_VERSION = 0.2.0
HOMESTEAD_HARDWARE_SITE = $(BR2_EXTERNAL_HOMESTEAD_PATH)/package/homestead-hardware/src
HOMESTEAD_HARDWARE_SITE_METHOD = local
HOMESTEAD_HARDWARE_DEPENDENCIES = host-rustc
# Project licensing has not yet been selected by the owner.
HOMESTEAD_HARDWARE_LICENSE = Not specified

define HOMESTEAD_HARDWARE_BUILD_CMDS
	$(TARGET_CXX) $(TARGET_CXXFLAGS) -std=c++17 -Os -fno-exceptions -fno-rtti \
		-c $(@D)/smbios.cpp -o $(@D)/smbios.o
	$(TARGET_AR) rcs $(@D)/libhs_smbios.a $(@D)/smbios.o
	$(HOST_DIR)/bin/rustc --edition=2021 --target $(RUSTC_TARGET_NAME) \
		-C linker=$(TARGET_CROSS)gcc -C opt-level=s -C panic=abort -C strip=symbols \
		-C link-arg=-Wl,-z,relro,-z,now -L native=$(@D) -l static=hs_smbios \
		$(@D)/main.rs -o $(@D)/homestead-hardware
endef

define HOMESTEAD_HARDWARE_INSTALL_TARGET_CMDS
	$(INSTALL) -D -m 0755 $(@D)/homestead-hardware $(TARGET_DIR)/usr/bin/homestead-hardware
endef

$(eval $(generic-package))

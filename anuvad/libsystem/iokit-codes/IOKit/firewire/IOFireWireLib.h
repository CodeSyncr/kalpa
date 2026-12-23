/*
 * Anuvad: used only to compile xnu's libsyscall/mach/error_codes.c, whose
 * err_iokit.sub includes IOFireWireFamily's <IOKit/firewire/IOFireWireLib.h>
 * for the bounds of its FireWire error ranges. IOFireWireFamily isn't one of
 * Anuvad's sources, so this gives just those bounds, read from the codes
 * err_iokit.sub's own comments give each message. It is not part of the
 * Anuvad SDK.
 */
#ifndef ANUVAD_IOKIT_FIREWIRE_CODES_H
#define ANUVAD_IOKIT_FIREWIRE_CODES_H
#include <IOKit/IOReturn.h>
#define anuvad_fw_err(c) (sys_iokit | sub_iokit_firewire | (c))
#define kIOConfigNoEntry                      anuvad_fw_err(0x001)
#define kIOFireWireBusReset                   anuvad_fw_err(0x020)
#define kIOFireWireBogusDCLProgram            anuvad_fw_err(0x101)
#define kIOFireWireCompleting                 anuvad_fw_err(0x104)
#define kIOFWMessageServiceIsRequestingClose  anuvad_fw_err(0x7d0)
#define kIOFWMessageTopologyChanged           anuvad_fw_err(0x7d2)
#endif

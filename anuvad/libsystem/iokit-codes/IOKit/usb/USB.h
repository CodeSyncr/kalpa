/*
 * Anuvad: used only to compile xnu's libsyscall/mach/error_codes.c, whose
 * err_iokit.sub includes IOUSBFamily's <IOKit/usb/USB.h> for the bounds of
 * its USB error ranges. IOUSBFamily isn't one of Anuvad's sources, so this
 * gives just those bounds, read from the codes err_iokit.sub's own comments
 * give each message. It is not part of the Anuvad SDK.
 */
#ifndef ANUVAD_IOKIT_USB_CODES_H
#define ANUVAD_IOKIT_USB_CODES_H
#include <IOKit/IOReturn.h>
#define anuvad_usb_err(c) (sys_iokit | sub_iokit_usb | (c))
#define kIOUSBCRCErr              anuvad_usb_err(0x01)
#define kIOUSBDataToggleErr       anuvad_usb_err(0x03)
#define kIOUSBPIDCheckErr         anuvad_usb_err(0x06)
#define kIOUSBWrongPIDErr         anuvad_usb_err(0x07)
#define kIOUSBReserved1Err        anuvad_usb_err(0x0a)
#define kIOUSBLinkErr             anuvad_usb_err(0x10)
#define kIOUSBDeviceNotHighSpeed  anuvad_usb_err(0x49)
#define kIOUSBTransactionTimeout  anuvad_usb_err(0x51)
#define kIOUSBConfigNotFound      anuvad_usb_err(0x56)
#define kIOUSBEndpointNotFound    anuvad_usb_err(0x57)
#define kIOUSBNotEnoughPowerErr   anuvad_usb_err(0x5d)
#define kIOUSBUnknownPipeErr      anuvad_usb_err(0x61)
#endif

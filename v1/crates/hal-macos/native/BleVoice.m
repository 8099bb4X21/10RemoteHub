// CoreBluetooth transport for remotes that macOS itself keeps connected (its HID link stays with
// the system) and that carry voice on the ATV Voice GATT service (AB5E0001). It only moves bytes:
// the protocol lives in remotehub-core's AtvVoiceSession, driven from Rust (ble_voice.rs).
//
// Every callback runs on one private serial queue. rh_ble_voice_stop() returns only after that
// queue has drained, and no callback runs afterwards.

#import <CoreBluetooth/CoreBluetooth.h>
#include <stdint.h>

typedef void (*rh_ble_voice_cb)(void *ctx, int32_t kind, const uint8_t *data, size_t len);

enum {
    RH_BLE_STATE = 0,  // 1 byte: 0 powered off, 1 unauthorized, 2 unsupported, 3 searching
    RH_BLE_READY = 1,  // UTF-8 "<identifier>\t<name>"; notifications on audio + control are on
    RH_BLE_GONE = 2,   // the remote disconnected or stopped answering
    RH_BLE_CTL = 3,    // control notification (AB5E0004)
    RH_BLE_AUDIO = 4,  // audio notification (AB5E0003)
    RH_BLE_PNP = 5,    // Device Information PnP ID value (2A50), 7 bytes
    RH_BLE_LOG = 6,    // UTF-8 diagnostic line
    RH_BLE_MODEL = 7,  // Device Information model number string (2A24)
    RH_BLE_BATTERY = 8, // Battery Level (2A19), 1 byte 0-100, at connect and on every change
};

static NSString *const kAtvService = @"AB5E0001-5A21-4F05-BC7D-AF01F617B664";
static NSString *const kAtvTx = @"AB5E0002-5A21-4F05-BC7D-AF01F617B664";
static NSString *const kAtvAudio = @"AB5E0003-5A21-4F05-BC7D-AF01F617B664";
static NSString *const kAtvCtl = @"AB5E0004-5A21-4F05-BC7D-AF01F617B664";
static const void *kQueueKey = &kQueueKey;

@interface RHBleVoice : NSObject <CBCentralManagerDelegate, CBPeripheralDelegate>
@end

@implementation RHBleVoice {
    rh_ble_voice_cb _cb;
    void *_ctx;
    dispatch_queue_t _queue;
    CBCentralManager *_central;
    CBPeripheral *_peripheral;
    CBCharacteristic *_tx;
    CBCharacteristic *_audio;
    CBCharacteristic *_ctl;
    BOOL _ready;
    BOOL _stopped;
    // Connected remotes with the voice service that turned out not to be the wanted one.
    NSMutableSet<NSUUID *> *_skipped;
}

- (instancetype)initWithCallback:(rh_ble_voice_cb)cb ctx:(void *)ctx {
    if ((self = [super init])) {
        _cb = cb;
        _ctx = ctx;
        _skipped = [NSMutableSet set];
        _queue = dispatch_queue_create("org.remotehub.ble-voice", DISPATCH_QUEUE_SERIAL);
        dispatch_queue_set_specific(_queue, kQueueKey, (void *)kQueueKey, NULL);
        _central = [[CBCentralManager alloc] initWithDelegate:self queue:_queue];
    }
    return self;
}

- (void)emit:(int32_t)kind bytes:(const void *)bytes length:(size_t)len {
    if (!_stopped) _cb(_ctx, kind, bytes, len);
}

- (void)emit:(int32_t)kind data:(NSData *)data {
    [self emit:kind bytes:data.bytes length:data.length];
}

- (void)emitState:(uint8_t)state {
    [self emit:RH_BLE_STATE bytes:&state length:1];
}

- (void)log:(NSString *)line {
    NSData *d = [line dataUsingEncoding:NSUTF8StringEncoding];
    [self emit:RH_BLE_LOG data:d];
}

- (void)searchLater:(double)seconds {
    __weak RHBleVoice *weakSelf = self;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(seconds * NSEC_PER_SEC)), _queue, ^{
        [weakSelf search];
    });
}

// The remote is paired to and connected by macOS; retrieveConnectedPeripherals finds it without
// scanning, and connecting only opens this app's use of the existing link.
- (void)search {
    if (_stopped || _peripheral || _central.state != CBManagerStatePoweredOn) return;
    CBUUID *svc = [CBUUID UUIDWithString:kAtvService];
    NSArray<CBPeripheral *> *found = [_central retrieveConnectedPeripheralsWithServices:@[ svc ]];
    CBPeripheral *pick = nil;
    for (CBPeripheral *p in found) {
        if (![_skipped containsObject:p.identifier]) {
            pick = p;
            break;
        }
    }
    if (!pick) {
        // Every candidate was skipped: forget them so a reconnected remote is tried again.
        [_skipped removeAllObjects];
        [self emitState:3];
        [self searchLater:3.0];
        return;
    }
    _peripheral = pick;
    _peripheral.delegate = self;
    [self log:[NSString stringWithFormat:@"connecting %@ (%lu with voice service)",
                                         _peripheral.name ?: @"?", (unsigned long)found.count]];
    [_central connectPeripheral:_peripheral options:nil];
}

- (void)drop:(NSString *)why {
    if (_peripheral) {
        _peripheral.delegate = nil;
        if (_central.state == CBManagerStatePoweredOn) [_central cancelPeripheralConnection:_peripheral];
    }
    BOOL wasKnown = _peripheral != nil;
    _peripheral = nil;
    _tx = _audio = _ctl = nil;
    _ready = NO;
    if (wasKnown) {
        [self log:why];
        [self emit:RH_BLE_GONE bytes:NULL length:0];
    }
}

- (void)skip {
    if (!_peripheral) return;
    [_skipped addObject:_peripheral.identifier];
    [self drop:@"not the wanted remote"];
    [self searchLater:0.2];
}

- (void)stop {
    [self drop:@"stopped"];
    _stopped = YES;
    _central.delegate = nil;
}

- (void)write:(NSData *)data {
    if (_stopped || !_peripheral || !_tx) return;
    CBCharacteristicWriteType type = (_tx.properties & CBCharacteristicPropertyWriteWithoutResponse)
                                         ? CBCharacteristicWriteWithoutResponse
                                         : CBCharacteristicWriteWithResponse;
    [_peripheral writeValue:data forCharacteristic:_tx type:type];
}

- (void)centralManagerDidUpdateState:(CBCentralManager *)central {
    switch (central.state) {
        case CBManagerStatePoweredOn:
            [self search];
            break;
        case CBManagerStateUnauthorized:
            [self drop:@"bluetooth unauthorized"];
            [self emitState:1];
            break;
        case CBManagerStateUnsupported:
            [self emitState:2];
            break;
        case CBManagerStatePoweredOff:
            [self drop:@"bluetooth powered off"];
            [self emitState:0];
            break;
        default:
            break;
    }
}

- (void)centralManager:(CBCentralManager *)central didConnectPeripheral:(CBPeripheral *)p {
    if (p != _peripheral) return;
    [p discoverServices:@[
        [CBUUID UUIDWithString:kAtvService], [CBUUID UUIDWithString:@"180A"], [CBUUID UUIDWithString:@"180F"]
    ]];
}

- (void)centralManager:(CBCentralManager *)central
    didFailToConnectPeripheral:(CBPeripheral *)p
                         error:(NSError *)error {
    if (p != _peripheral) return;
    [self drop:[NSString stringWithFormat:@"connect failed: %@", error.localizedDescription]];
    [self searchLater:3.0];
}

- (void)centralManager:(CBCentralManager *)central
    didDisconnectPeripheral:(CBPeripheral *)p
                      error:(NSError *)error {
    if (p != _peripheral) return;
    [self drop:[NSString stringWithFormat:@"disconnected: %@", error.localizedDescription ?: @"-"]];
    [self searchLater:2.0];
}

- (void)peripheral:(CBPeripheral *)p didDiscoverServices:(NSError *)error {
    if (p != _peripheral) return;
    if (error) [self log:[NSString stringWithFormat:@"services: %@", error.localizedDescription]];
    for (CBService *s in p.services) {
        if ([s.UUID isEqual:[CBUUID UUIDWithString:kAtvService]]) {
            [p discoverCharacteristics:@[
                [CBUUID UUIDWithString:kAtvTx], [CBUUID UUIDWithString:kAtvAudio],
                [CBUUID UUIDWithString:kAtvCtl]
            ]
                            forService:s];
        } else if ([s.UUID isEqual:[CBUUID UUIDWithString:@"180A"]]) {
            [p discoverCharacteristics:@[ [CBUUID UUIDWithString:@"2A50"], [CBUUID UUIDWithString:@"2A24"] ]
                            forService:s];
        } else if ([s.UUID isEqual:[CBUUID UUIDWithString:@"180F"]]) {
            [p discoverCharacteristics:@[ [CBUUID UUIDWithString:@"2A19"] ] forService:s];
        }
    }
}

- (void)peripheral:(CBPeripheral *)p
    didDiscoverCharacteristicsForService:(CBService *)service
                                   error:(NSError *)error {
    if (p != _peripheral) return;
    if (error) [self log:[NSString stringWithFormat:@"characteristics: %@", error.localizedDescription]];
    for (CBCharacteristic *c in service.characteristics) {
        if ([c.UUID isEqual:[CBUUID UUIDWithString:kAtvTx]]) {
            _tx = c;
        } else if ([c.UUID isEqual:[CBUUID UUIDWithString:kAtvAudio]]) {
            _audio = c;
            [p setNotifyValue:YES forCharacteristic:c];
        } else if ([c.UUID isEqual:[CBUUID UUIDWithString:kAtvCtl]]) {
            _ctl = c;
            [p setNotifyValue:YES forCharacteristic:c];
        } else if ([c.UUID isEqual:[CBUUID UUIDWithString:@"2A50"]] ||
                   [c.UUID isEqual:[CBUUID UUIDWithString:@"2A24"]]) {
            [p readValueForCharacteristic:c];
        } else if ([c.UUID isEqual:[CBUUID UUIDWithString:@"2A19"]]) {
            [p readValueForCharacteristic:c];
            if (c.properties & CBCharacteristicPropertyNotify) [p setNotifyValue:YES forCharacteristic:c];
        }
    }
}

- (void)peripheral:(CBPeripheral *)p
    didUpdateNotificationStateForCharacteristic:(CBCharacteristic *)c
                                          error:(NSError *)error {
    if (p != _peripheral) return;
    if (error) {
        [self log:[NSString stringWithFormat:@"notify %@: %@", c.UUID.UUIDString, error.localizedDescription]];
        return;
    }
    if (!_ready && _tx && _audio.isNotifying && _ctl.isNotifying) {
        _ready = YES;
        NSString *ready = [NSString stringWithFormat:@"%@\t%@", p.identifier.UUIDString, p.name ?: @""];
        [self emit:RH_BLE_READY data:[ready dataUsingEncoding:NSUTF8StringEncoding]];
    }
}

- (void)peripheral:(CBPeripheral *)p
    didUpdateValueForCharacteristic:(CBCharacteristic *)c
                              error:(NSError *)error {
    if (p != _peripheral || error || !c.value) return;
    if (c == _audio) {
        [self emit:RH_BLE_AUDIO data:c.value];
    } else if (c == _ctl) {
        [self emit:RH_BLE_CTL data:c.value];
    } else if ([c.UUID isEqual:[CBUUID UUIDWithString:@"2A50"]]) {
        [self emit:RH_BLE_PNP data:c.value];
    } else if ([c.UUID isEqual:[CBUUID UUIDWithString:@"2A24"]]) {
        [self emit:RH_BLE_MODEL data:c.value];
    } else if ([c.UUID isEqual:[CBUUID UUIDWithString:@"2A19"]]) {
        [self emit:RH_BLE_BATTERY data:c.value];
    }
}

- (void)peripheral:(CBPeripheral *)p didWriteValueForCharacteristic:(CBCharacteristic *)c error:(NSError *)error {
    if (error) [self log:[NSString stringWithFormat:@"write: %@", error.localizedDescription]];
}

- (dispatch_queue_t)queue {
    return _queue;
}

@end

void *rh_ble_voice_start(rh_ble_voice_cb cb, void *ctx) {
    RHBleVoice *v = [[RHBleVoice alloc] initWithCallback:cb ctx:ctx];
    return (__bridge_retained void *)v;
}

void rh_ble_voice_write(void *handle, const uint8_t *data, size_t len) {
    RHBleVoice *v = (__bridge RHBleVoice *)handle;
    NSData *d = [NSData dataWithBytes:data length:len];
    dispatch_async(v.queue, ^{
        [v write:d];
    });
}

void rh_ble_voice_skip(void *handle) {
    RHBleVoice *v = (__bridge RHBleVoice *)handle;
    dispatch_async(v.queue, ^{
        [v skip];
    });
}

void rh_ble_voice_stop(void *handle) {
    RHBleVoice *v = (__bridge_transfer RHBleVoice *)handle;
    if (dispatch_get_specific(kQueueKey) == kQueueKey) {
        // Called from inside one of our own callbacks: keep the object alive until it returns.
        [v stop];
        dispatch_async(v.queue, ^{
            [v stop];
        });
    } else {
        dispatch_sync(v.queue, ^{
            [v stop];
        });
    }
}

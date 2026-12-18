#pragma once
#import <Foundation/Foundation.h>
#include "../../include/pico.h"
NS_ASSUME_NONNULL_BEGIN
typedef int32_t (*PVSend)(const uint8_t *, size_t, uint32_t);
typedef size_t (*PVReceive)(uint8_t *, size_t, uint32_t *);
typedef void (*PVGame)(const float *, size_t);
// Loaded on the first explicit screen command, no video symbols in the main binary.
@protocol PVVideo <NSObject>
- (instancetype)initWithSend:(PVSend)send receive:(PVReceive)receive game:(PVGame)game;
@property(copy) void (^picked)(void);
@property(copy) void (^stopped)(NSString *);
- (void)pick;
- (void)capture:(BOOL)active quality:(NSInteger)quality audio:(BOOL)audio;
- (void)watch;
- (void)stop;
@end
NS_ASSUME_NONNULL_END

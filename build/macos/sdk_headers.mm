/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

#import <Foundation/Foundation.h>
#import <Metal/Metal.h>

#include <vector>

int main() {
  std::vector<int> values{1, 2, 3};
  @autoreleasepool {
    if (__builtin_available(macOS 26.0, *)) {
      MTL4CompilerDescriptor *descriptor = [MTL4CompilerDescriptor new];
      descriptor.label = @"SDK compatibility check";
    }
  }
  return values.size() == 3 ? 0 : 1;
}

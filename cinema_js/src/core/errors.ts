// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * The kinds of error the viewer gives, from Cinema's list where one fits. `WrongBase` and
 * `RefreshRequired` refuse a change file the loaded model cannot take; load the full model.
 */
export type ViewerErrorCode =
  | 'InvalidValue'
  | 'NotFound'
  | 'CapabilityMissing'
  | 'KernelLost'
  | 'WrongBase'
  | 'RefreshRequired';

/** An error of the viewer itself, as opposed to golf's `GolfError`. */
export class ViewerError extends Error {
  /** What kind of error it is. */
  readonly code: ViewerErrorCode;
  /** The option or argument the error is about, where there is one. */
  readonly path: string | undefined;

  constructor(code: ViewerErrorCode, message: string, path?: string) {
    super(message);
    this.name = 'ViewerError';
    this.code = code;
    this.path = path;
  }
}

/** A `ViewerError` with code `InvalidValue` about `where`. */
export function invalid(where: string, message: string): ViewerError {
  return new ViewerError('InvalidValue', `${where}: ${message}`, where);
}

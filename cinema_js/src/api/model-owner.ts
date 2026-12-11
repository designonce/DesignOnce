// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

/** Process-local identity for a model incarnation in a session. Never serialize it. */
export type ModelOwnerToken = Readonly<{ session: symbol; incarnation: symbol }>;

/** A successful session change, shared with every viewer showing the owner. */
export type OwnerCommit = Readonly<{
  owner: ModelOwnerToken;
  revision: number;
  kind: 'geometry' | 'tree' | 'remove';
}>;

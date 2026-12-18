/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Templates for a ChatGPT Site running golf's live viewer on the Vinext Cloudflare Worker
//! starter with D1 (`DB`) for ordered progress events and R2 (`BUCKET`) for content-addressed
//! transfer blobs.

/// Drizzle SQLite schema for ordered progress events.
pub(super) const DB_SCHEMA_TS: &str = r#"// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0
import { integer, sqliteTable, text } from "drizzle-orm/sqlite-core";

export const golfRuntime = sqliteTable("golf_runtime", {
  id: integer("id").primaryKey(),
  value: text("value").notNull(),
  at: integer("at").notNull(),
});

export const golfSelection = sqliteTable("golf_selection", {
  id: integer("id").primaryKey(),
  value: text("value").notNull(),
  at: integer("at").notNull(),
});

export const golfPresence = sqliteTable("golf_presence", {
  id: integer("id").primaryKey(),
  at: integer("at").notNull(),
});

export const golfPose = sqliteTable("golf_pose", {
  id: integer("id").primaryKey(),
  generation: text("generation").notNull(),
  counter: integer("counter").notNull(),
  value: text("value").notNull(),
});

export const golfEvents = sqliteTable("golf_events", {
  cursor: integer("cursor").primaryKey({ autoIncrement: true }),
  eventId: text("event_id").notNull().unique(),
  schema: integer("schema").notNull().default(1),
  at: integer("at").notNull(),
  type: text("type").notNull(),
  payloadJson: text("payload_json").notNull(),
  payloadSha256: text("payload_sha256").notNull(),
});
"#;

/// Initial SQL migration creating the `golf_events` table and unique event ID index.
pub(super) const MIGRATION_SQL: &str = r#"CREATE TABLE IF NOT EXISTS `golf_events` (
	`cursor` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`event_id` text NOT NULL,
	`schema` integer DEFAULT 1 NOT NULL,
	`at` integer NOT NULL,
	`type` text NOT NULL,
	`payload_json` text NOT NULL,
	`payload_sha256` text NOT NULL
);
--> statement-breakpoint
CREATE UNIQUE INDEX IF NOT EXISTS `golf_events_event_id_unique` ON `golf_events` (`event_id`);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `golf_selection` (
	`id` integer PRIMARY KEY NOT NULL,
	`value` text NOT NULL,
	`at` integer NOT NULL
);
"#;

pub(super) const SELECTION_MIGRATION_SQL: &str = r#"CREATE TABLE IF NOT EXISTS `golf_selection` (
	`id` integer PRIMARY KEY NOT NULL,
	`value` text NOT NULL,
	`at` integer NOT NULL
);
"#;

pub(super) const RUNTIME_MIGRATION_SQL: &str = r#"CREATE TABLE IF NOT EXISTS `golf_runtime` (
	`id` integer PRIMARY KEY NOT NULL,
	`value` text NOT NULL,
	`at` integer NOT NULL
);
"#;

/// The table holding when a page last polled `api/events`.
pub(super) const PRESENCE_MIGRATION_SQL: &str = r#"CREATE TABLE IF NOT EXISTS `golf_presence` (
	`id` integer PRIMARY KEY NOT NULL,
	`at` integer NOT NULL
);
"#;

/// A single replaceable camera sample outside the event log.
pub(super) const POSE_MIGRATION_SQL: &str = r#"CREATE TABLE IF NOT EXISTS golf_pose (
    id INTEGER PRIMARY KEY, generation TEXT NOT NULL, counter INTEGER NOT NULL, value TEXT NOT NULL
);
"#;

/// TypeScript declaration extending the starter's `Cloudflare.Env` with the write-key verifier.
pub(super) const CLOUDFLARE_ENV_AUGMENT: &str = r#"
declare namespace Cloudflare {
  interface Env {
    GOLF_WRITE_KEY_SHA256?: string;
  }
}
"#;

/// Shared Worker helpers for write-key verification, SHA-256 hashing and bounded body reads.
pub(super) const API_AUTH_TS: &str = include_str!("auth.ts");

/// `app/api/events/route.ts`: idempotent D1 event ingest (`POST`) and cursor polling (`GET`). A
/// page's poll, marked `page=1`, records when a page was last open.
pub(super) const API_EVENTS_ROUTE_TS: &str = include_str!("events.ts");

/// `app/api/runtime/route.ts`: the latest stage health and loaded models.
pub(super) const API_RUNTIME_ROUTE_TS: &str = include_str!("runtime.ts");

pub(super) const API_SELECTION_ROUTE_TS: &str = include_str!("selection.ts");

/// `app/api/presence/route.ts`: when a page last polled `api/events`, for golf live.
pub(super) const API_PRESENCE_ROUTE_TS: &str = include_str!("presence.ts");

/// `app/api/blobs/[id]/route.ts`: content-addressed R2 blob upload (`PUT`) and streaming (`GET`).
pub(super) const API_BLOBS_ROUTE_TS: &str = include_str!("blobs.ts");

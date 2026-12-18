// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Cinema JS: a viewer for golf models in web pages (DESIGN.md §5).

import { useBrowserPort, useObjReader } from './api/viewer.ts';
import { createRenderPort } from './render/port.ts';
import { objEvents } from './transfer/obj.ts';

useBrowserPort(createRenderPort);
useObjReader(objEvents);

// Cinema's camera code is ready before the page can make a viewer.

export type { Annotation, AnnotationOptions } from './api/annotation.ts';
export type {
  AssemblyTree,
  ModelInfo,
  TreeMark,
  TreeRow,
  TreeState,
  TreeTarget,
} from './api/assembly-tree.ts';
export { treeKey } from './api/assembly-tree.ts';
export type {
  ArcDatum,
  Datum,
  DatumOptions,
  LineDatum,
  MeshDatum,
  PlaneDatum,
  PointDatum,
} from './api/datum.ts';
export type { DisplayEntry, DisplayStyle } from './api/display-layer.ts';
export type {
  ModelVisibilityChangeEvent,
  ReferenceChangeEvent,
  SelectionChangeEvent,
  ViewerEvent,
  ViewerEventMap,
  ViewerEventName,
} from './api/events.ts';
export { golf } from './api/golf.ts';
export type { GroupColour, SelectedObject, SelectionGroup, SelectOptions } from './api/groups.ts';
export type { Keyframe } from './api/keyframes.ts';
export {
  type LeaderBox,
  type LeaderInput,
  type LeaderLayoutOptions,
  type LeaderPlace,
  layoutLeaders,
} from './api/leader-layout.ts';
export { type LinkOptions, link } from './api/link.ts';
export type {
  Instance,
  InstanceList,
  Model,
  Node,
  OwnStyles,
  PartUse,
  Script,
  Selection,
  Styled,
} from './api/model.ts';
export { ownStyles, restoreOwnStyles } from './api/model.ts';
export type { CapturedCamera } from './api/port.ts';
export type {
  AnyReference,
  Reference,
  ReferenceData,
  ReferenceFace,
  ReferenceFields,
  ReferenceKind,
  ReferenceOptions,
  ReferencePatch,
  ReferenceVectors,
} from './api/reference-types.ts';
export {
  applyDisplay,
  applyModelDisplay,
  applyRender,
  CAPTURE_SAMPLES,
  captureRender,
  captureRenderTiles,
  type DisplayRecord,
  drawRender,
  drawRenderTiles,
  RENDER_RECIPE,
  type RenderCapture,
  type RenderRequest,
  type RenderScene,
  renderCamera,
} from './api/render-request.ts';
export type {
  RevisionController,
  RevisionMove,
  RevisionObject,
  RevisionOptions,
  RevisionPair,
  RevisionState,
  RevisionStop,
} from './api/revisions.ts';
export {
  SECTION_CAP_COLOR,
  SECTION_OUTLINE,
  type Section,
  SectionCap,
  type SectionOptions,
  type SectionOutline,
  type SectionPatch,
} from './api/section.ts';
export {
  loadSimulation,
  readSimulation,
  type SimulationEvent,
  type SimulationFrame,
  type SimulationJoint,
  type SimulationJointDefinition,
  SimulationPlayback,
  type SimulationPose,
  type SimulationRecording,
  sampleSimulation,
} from './api/simulation.ts';
export { type SimulationGizmoOptions, simulationGizmoShapes } from './api/simulation-gizmos.ts';
export {
  createSimulationInspector,
  type SimulationInspector,
  type SimulationInspectorOptions,
} from './api/simulation-inspector.ts';
export {
  fetchSystemRecording,
  loadSystemRecording,
  readSystemRecording,
  recordedSystemVariables,
  type SystemBody,
  type SystemColumnBlock,
  type SystemColumnBlocks,
  type SystemColumnInput,
  type SystemColumnList,
  type SystemComponent,
  type SystemElement,
  type SystemEventAction,
  type SystemEventRecord,
  type SystemExaggeration,
  type SystemExaggerationState,
  type SystemGroup,
  type SystemLoadOptions,
  type SystemMeasureView,
  type SystemMetadata,
  type SystemMonitorResult,
  type SystemMotion,
  type SystemMotionScale,
  type SystemMotionScales,
  type SystemNode,
  type SystemPart,
  SystemPlayback,
  type SystemPlaybackOptions,
  type SystemPose,
  type SystemRecording,
  type SystemRecordingInput,
  type SystemScopeLimit,
  type SystemScopeSeries,
  type SystemScopeView,
  type SystemSegment,
  type SystemSegmentInput,
  type SystemSeries,
  type SystemTrace,
  type SystemTracePath,
  type SystemTraceView,
  type SystemVariable,
  type SystemViews,
  sampleSystem,
  sampleSystemBodies,
  systemMotionScales,
  systemTimeRange,
  systemTracePath,
  systemTraceShapes,
  systemUnit,
  traceSystem,
} from './api/system.ts';
export {
  createSystemDiagram,
  type SystemDiagram,
  type SystemDiagramBlock,
  type SystemDiagramGroup,
  type SystemDiagramJunction,
  type SystemDiagramModel,
  type SystemDiagramOptions,
  type SystemDiagramWire,
  systemDiagramModel,
} from './api/system-diagram.ts';
export {
  createSystemInspector,
  type SystemInspector,
  type SystemInspectorOptions,
} from './api/system-inspector.ts';
export {
  createSystemEvents,
  createSystemMeasures,
  type SystemEventsOptions,
  type SystemMeasureRow,
  type SystemMeasuresOptions,
  type SystemPanel,
  systemMeasureRows,
} from './api/system-panels.ts';
export {
  createSystemScopes,
  type SystemScopes,
  type SystemScopesOptions,
} from './api/system-scopes.ts';
export { SYSTEM_THEMES } from './api/system-theme.ts';
export type { SystemSource, SystemTheme } from './api/system-ui.ts';
export type { Tour, TourOptions, TourStep } from './api/tour.ts';
export {
  type CaptureOptions,
  type CaptureTile,
  createViewer,
  type LoadOptions,
  type LoadPartOptions,
  type PartSource,
  type Selectable,
  type Viewer,
  type ViewerHit,
  type ViewerParts,
} from './api/viewer.ts';
export type {
  BindingOverrides,
  BindingSlot,
  BindingSpec,
  InputBinding,
  Keys,
  MouseButtons,
  ViewerBindings,
} from './core/binding-types.ts';
export {
  Camera,
  type CameraJson,
  type CameraState,
  type CameraValues,
  type FitTarget,
  type ViewOffset,
} from './core/camera.ts';
export { ViewerError, type ViewerErrorCode } from './core/errors.ts';
export { look } from './core/look.ts';
export { type OccurrenceRef, sameOccurrence } from './core/occurrence.ts';
export type { ViewerConfiguration, ViewerOptions } from './core/options.ts';
export type { Shape, ShapeStyle } from './core/shapes.ts';
export { interpolateView } from './core/smoothing.ts';
export type { StyleOptions, StyleRead } from './core/style.ts';
export type { SurfaceGridLook, SurfaceGridOptions } from './core/surface-grid.ts';
export { Vec3 } from './core/vec3.ts';
export { VIEW_NAMES, type ViewName } from './core/views.ts';
export type { InspectMeasurement, InspectReport } from './kernel/inspect.ts';
export {
  formatMeasurementValue,
  hasPresentationView,
  measurementLabel,
  selectMeasurement,
} from './present/measurement.ts';
export {
  createPresenter,
  type Presentation,
  type Presenter,
  type PresentOptions,
} from './present/present.ts';
export {
  type PartInfo,
  type Report,
  type ReportConfig,
  type ReportStep,
  report,
} from './report/report.ts';
export {
  artifactChannel,
  cinemaReview,
  localChannel,
  QuestionSet,
  reviewHandles,
  Thread,
} from './report/review.ts';
export type { SavedModel, SavedSelection } from './transfer/selection.ts';
export { version } from './version.ts';

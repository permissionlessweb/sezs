export type SceneLayout =
  | "title"
  | "desktop"
  | "phone"
  | "combo"
  | "placeholder"
  | "endcard";

export type Scene = {
  id: string;
  role: "intro" | "step" | "outro";
  startFrame: number;
  durationInFrames: number;
  title: string;
  subtitle: string;
  action: string;
  flowNode: string | null;
  layout: SceneLayout;
  desktopSrc: string | null;
  phoneSrc: string | null;
  audioSrc: string | null;
  callout: string | null;
  placeholderLabel: string | null;
  gap: string | null;
};

export type Timeline = {
  guideId: string;
  title: string;
  audience: string;
  durationInFrames: number;
  fps: number;
  flowSvgSrc: string;
  featurePills: string[];
  cta: string;
  scenes: Scene[];
};

export type ClickEvent = {
  t_ms: number;
  type: "move" | "click";
  x: number;
  y: number;
  button?: "left" | "right";
  selector?: string | null;
};

export type ClickTrack = {
  schema_version: string;
  guide_id: string;
  steps: {step_id: string; events: ClickEvent[]}[];
};

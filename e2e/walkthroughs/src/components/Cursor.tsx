import React from "react";
import {interpolate, useCurrentFrame, useVideoConfig} from "remotion";
import type {ClickEvent} from "../types";
import {palette} from "../palette";

function positionAt(events: ClickEvent[], timeMs: number): {x: number; y: number; clicking: boolean; hidden: boolean} {
  if (events.length === 0) {
    return {x: 0.7, y: 0.55, clicking: false, hidden: true};
  }
  const sorted = [...events].sort((a, b) => a.t_ms - b.t_ms);
  if (timeMs <= sorted[0].t_ms) {
    return {x: sorted[0].x, y: sorted[0].y, clicking: false, hidden: false};
  }
  for (let i = 0; i < sorted.length - 1; i++) {
    const a = sorted[i];
    const b = sorted[i + 1];
    if (timeMs <= b.t_ms) {
      const t = (timeMs - a.t_ms) / Math.max(1, b.t_ms - a.t_ms);
      const ease = t * t * (3 - 2 * t);
      return {
        x: a.x + (b.x - a.x) * ease,
        y: a.y + (b.y - a.y) * ease,
        clicking: b.type === "click" && timeMs >= b.t_ms - 80,
        hidden: false,
      };
    }
  }
  const last = sorted[sorted.length - 1];
  return {x: last.x, y: last.y, clicking: false, hidden: false};
}

export const Cursor: React.FC<{
  events?: ClickEvent[];
  width: number;
  height: number;
  hideDuringFrames?: number;
}> = ({events = [], width, height, hideDuringFrames = 16}) => {
  const frame = useCurrentFrame();
  const {fps} = useVideoConfig();
  const transitionHide = frame < hideDuringFrames;
  const {x, y, clicking, hidden} = positionAt(events, (frame / fps) * 1000);
  if (hidden || events.length === 0 || transitionHide) {
    return null;
  }
  const scale = clicking ? 0.86 : 1;
  const opacity = interpolate(frame, [hideDuringFrames, hideDuringFrames + 8], [0, 1], {
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
  return (
    <div
      style={{
        position: "absolute",
        left: x * width,
        top: y * height,
        width: 36,
        height: 36,
        transform: `translate(-4px, -2px) scale(${scale * 1.5})`,
        transformOrigin: "top left",
        opacity,
        pointerEvents: "none",
        zIndex: 5,
        filter: "drop-shadow(0 2px 4px rgba(0,0,0,0.65))",
      }}
    >
      <svg viewBox="0 0 24 24" width="24" height="24">
        <path
          d="M4 3.5l14.5 11.2-6.2.5 3.6 7.1-2.6 1.3-3.5-7.2-4.3 4.1z"
          fill={palette.hot}
          stroke={palette.field}
          strokeWidth="1.2"
        />
      </svg>
    </div>
  );
};

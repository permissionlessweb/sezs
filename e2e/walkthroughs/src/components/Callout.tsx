import React from "react";
import {interpolate, spring, useCurrentFrame, useVideoConfig} from "remotion";
import {layout, palette} from "../palette";
import {sans} from "../fonts";

export const Callout: React.FC<{
  text: string;
  appearFrame?: number;
  holdSeconds?: number;
  style?: React.CSSProperties;
}> = ({
  text,
  appearFrame = 20,
  holdSeconds = layout.calloutHoldSeconds,
  style,
}) => {
  const frame = useCurrentFrame();
  const {fps} = useVideoConfig();
  const local = frame - appearFrame;
  const holdFrames = Math.round(holdSeconds * fps);
  const scale = spring({
    frame: Math.max(0, local),
    fps,
    config: layout.spring,
    durationInFrames: 18,
  });
  const fadeOut = interpolate(local, [holdFrames, holdFrames + 10], [1, 0], {
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
  if (local < 0 || fadeOut <= 0) {
    return null;
  }
  return (
    <div
      style={{
        transform: `scale(${scale})`,
        opacity: fadeOut,
        background: "rgba(7,7,10,0.88)",
        color: palette.hot,
        border: `1px solid ${palette.core}`,
        borderRadius: 999,
        padding: "12px 22px",
        fontFamily: sans,
        fontSize: 20,
        fontWeight: 500,
        letterSpacing: "0.01em",
        boxShadow: "0 12px 40px rgba(0,0,0,0.45), 0 0 24px rgba(255,179,71,0.18)",
        whiteSpace: "nowrap",
        maxWidth: 640,
        overflow: "hidden",
        textOverflow: "ellipsis",
        pointerEvents: "none",
        ...style,
      }}
    >
      {text}
    </div>
  );
};

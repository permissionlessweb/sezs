import React from "react";
import {interpolate, spring, useCurrentFrame, useVideoConfig} from "remotion";
import {layout, palette} from "../palette";
import {sans, serif} from "../fonts";

export const EndCard: React.FC<{
  title: string;
  cta: string;
  pills: string[];
}> = ({title, cta, pills}) => {
  const frame = useCurrentFrame();
  const {fps} = useVideoConfig();
  const enter = spring({frame, fps, config: layout.spring, durationInFrames: 22});
  const fade = interpolate(frame, [0, 10], [0, 1], {
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
  return (
    <div
      style={{
        position: "absolute",
        inset: 0,
        display: "flex",
        flexDirection: "column",
        alignItems: "center",
        justifyContent: "center",
        gap: 36,
        opacity: fade,
        transform: `translateY(${(1 - enter) * 24}px)`,
        padding: 80,
        textAlign: "center",
      }}
    >
      <div
        style={{
          fontFamily: sans,
          letterSpacing: "0.18em",
          textTransform: "uppercase",
          color: palette.core,
          fontSize: 16,
        }}
      >
        Speak-Ez Sessions
      </div>
      <h2
        style={{
          fontFamily: serif,
          fontSize: 80,
          color: palette.hot,
          margin: 0,
          lineHeight: 1.05,
          maxWidth: 1400,
        }}
      >
        {title}
      </h2>
      <div style={{display: "flex", gap: 14, flexWrap: "wrap", justifyContent: "center"}}>
        {pills.map((pill, i) => {
          const s = spring({
            frame: Math.max(0, frame - 8 - i * 4),
            fps,
            config: layout.spring,
            durationInFrames: 18,
          });
          return (
            <span
              key={pill}
              style={{
                transform: `scale(${s})`,
                border: `1px solid ${palette.core}`,
                color: palette.pale,
                fontFamily: sans,
                fontSize: 20,
                borderRadius: 999,
                padding: "10px 22px",
                background: "rgba(7,7,10,0.65)",
              }}
            >
              {pill}
            </span>
          );
        })}
      </div>
      <p
        style={{
          fontFamily: sans,
          fontSize: 28,
          color: palette.ink,
          margin: 0,
          maxWidth: 900,
        }}
      >
        {cta}
      </p>
    </div>
  );
};

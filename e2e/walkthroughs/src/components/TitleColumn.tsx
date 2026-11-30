import React from "react";
import {interpolate, useCurrentFrame} from "remotion";
import {layout, palette} from "../palette";
import {sans, serif} from "../fonts";

export const TitleColumn: React.FC<{
  kicker?: string;
  title: string;
  subtitle: string;
  children?: React.ReactNode;
}> = ({kicker, title, subtitle, children}) => {
  const frame = useCurrentFrame();
  const opacity = interpolate(frame, [0, layout.fadeFrames], [0, 1], {
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
  const shift = interpolate(frame, [0, layout.fadeFrames], [16, 0], {
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });

  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: layout.leftWidth,
        height: layout.height,
        padding: "88px 56px 56px 72px",
        boxSizing: "border-box",
        opacity,
        transform: `translateY(${shift}px)`,
        display: "flex",
        flexDirection: "column",
        gap: 28,
      }}
    >
      {kicker ? (
        <div
          style={{
            fontFamily: sans,
            fontSize: 16,
            letterSpacing: "0.16em",
            textTransform: "uppercase",
            color: palette.core,
            fontWeight: 500,
          }}
        >
          {kicker}
        </div>
      ) : null}
      <h1
        style={{
          fontFamily: serif,
          fontWeight: 600,
          fontSize: title.length > 28 ? 64 : 76,
          lineHeight: 1.05,
          color: palette.hot,
          margin: 0,
        }}
      >
        {title}
      </h1>
      <p
        style={{
          fontFamily: sans,
          fontWeight: 400,
          fontSize: 26,
          lineHeight: 1.45,
          color: palette.ink,
          margin: 0,
          maxWidth: 620,
        }}
      >
        {subtitle}
      </p>
      <div style={{flex: 1, minHeight: 0, display: "flex", alignItems: "flex-end"}}>
        {children}
      </div>
    </div>
  );
};

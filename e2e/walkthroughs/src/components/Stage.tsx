import React from "react";
import {AbsoluteFill} from "remotion";
import {palette} from "../palette";

export const Stage: React.FC<{children: React.ReactNode}> = ({children}) => {
  return (
    <AbsoluteFill
      style={{
        backgroundColor: palette.field,
        backgroundImage: [
          "radial-gradient(ellipse at 50% 28%, rgba(160,82,26,0.28), transparent 58%)",
          "radial-gradient(ellipse at 78% 82%, rgba(255,179,71,0.10), transparent 50%)",
          "radial-gradient(ellipse at 18% 88%, rgba(255,241,201,0.04), transparent 42%)",
        ].join(", "),
        color: palette.ink,
        overflow: "hidden",
      }}
    >
      {children}
    </AbsoluteFill>
  );
};

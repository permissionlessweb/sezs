import React from "react";
import {layout, palette} from "../palette";
import {sans, serif} from "../fonts";

export const PlaceholderCard: React.FC<{
  guideId: string;
  stepId: string;
  action: string;
  gap?: string | null;
  width?: number;
  height?: number;
}> = ({guideId, stepId, action, gap, width = 980, height = 640}) => {
  return (
    <div
      style={{
        width,
        height,
        borderRadius: layout.windowRadius,
        boxSizing: "border-box",
        padding: "48px 56px",
        background: "linear-gradient(180deg, #121218 0%, #07070a 100%)",
        border: `1px solid ${palette.hair2}`,
        boxShadow: "0 28px 80px rgba(0,0,0,0.45)",
        display: "flex",
        flexDirection: "column",
        justifyContent: "center",
        gap: 18,
      }}
    >
      <div
        style={{
          fontFamily: sans,
          fontSize: 14,
          letterSpacing: "0.18em",
          textTransform: "uppercase",
          color: palette.core,
        }}
      >
        Capture pending
      </div>
      <div style={{fontFamily: serif, fontSize: 44, color: palette.hot, lineHeight: 1.15}}>
        {action || stepId}
      </div>
      <div style={{fontFamily: sans, fontSize: 20, color: palette.dim}}>
        {guideId} · {stepId}
      </div>
      {gap ? (
        <div style={{fontFamily: sans, fontSize: 18, color: palette.pale, marginTop: 8, maxWidth: 760}}>
          {gap}
        </div>
      ) : null}
    </div>
  );
};

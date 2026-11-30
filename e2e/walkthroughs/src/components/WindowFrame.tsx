import React from "react";
import {Img, staticFile} from "remotion";
import {layout, palette} from "../palette";

const lights = ["#ff5f57", "#febc2e", "#28c840"] as const;

export const WindowFrame: React.FC<{
  src: string;
  title?: string;
  width?: number;
  height?: number;
  style?: React.CSSProperties;
}> = ({src, title = "Speak-Ez Sessions", width = 980, height = 640, style}) => {
  const bar = 36;
  return (
    <div
      style={{
        width,
        height,
        borderRadius: layout.windowRadius,
        overflow: "hidden",
        background: palette.windowChrome,
        boxShadow: "0 28px 80px rgba(0,0,0,0.55), 0 0 0 1px rgba(247,217,168,0.16)",
        display: "flex",
        flexDirection: "column",
        ...style,
      }}
    >
      <div
        style={{
          height: bar,
          flexShrink: 0,
          display: "flex",
          alignItems: "center",
          gap: 8,
          padding: "0 14px",
          background: "rgba(7,7,10,0.72)",
        }}
      >
        {lights.map((color) => (
          <span
            key={color}
            style={{
              width: 12,
              height: 12,
              borderRadius: "50%",
              background: color,
              boxShadow: "0 0 0 0.5px rgba(0,0,0,0.35)",
            }}
          />
        ))}
        <span
          style={{
            flex: 1,
            textAlign: "center",
            fontSize: 13,
            color: palette.dim,
            letterSpacing: "0.02em",
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
            paddingRight: 44,
          }}
        >
          {title}
        </span>
      </div>
      <div style={{flex: 1, minHeight: 0, background: palette.field, position: "relative"}}>
        <Img
          src={src.startsWith("/") || src.startsWith("http") ? src : staticFile(src)}
          style={{width: "100%", height: "100%", objectFit: "cover", objectPosition: "top"}}
        />
      </div>
    </div>
  );
};

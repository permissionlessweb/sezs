import React from "react";
import {Img, staticFile} from "remotion";
import {layout, palette} from "../palette";

export const PhoneFrame: React.FC<{
  src: string;
  width?: number;
  height?: number;
  style?: React.CSSProperties;
}> = ({src, width = 360, height = 740, style}) => {
  return (
    <div
      style={{
        width,
        height,
        borderRadius: layout.phoneRadius,
        overflow: "hidden",
        background: palette.field,
        boxShadow: "0 28px 80px rgba(0,0,0,0.55), 0 0 0 2px rgba(247,217,168,0.2)",
        position: "relative",
        ...style,
      }}
    >
      <Img
        src={src.startsWith("/") || src.startsWith("http") ? src : staticFile(src)}
        style={{width: "100%", height: "100%", objectFit: "cover", objectPosition: "top"}}
      />
      <div
        style={{
          position: "absolute",
          left: "50%",
          bottom: 10,
          transform: "translateX(-50%)",
          width: 96,
          height: 5,
          borderRadius: 3,
          background: "rgba(236,230,220,0.35)",
        }}
      />
    </div>
  );
};

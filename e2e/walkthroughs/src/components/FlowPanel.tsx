import React, {useEffect, useState} from "react";
import {continueRender, delayRender, staticFile} from "remotion";
import {palette} from "../palette";

function cssEscape(value: string): string {
  return value.replace(/[^A-Za-z0-9_-]/g, "\\$&");
}

function highlightSvg(svg: string, flowNode: string | null): string {
  const node = flowNode ? cssEscape(flowNode) : "";
  const style = flowNode
    ? `<style>
        g[id*="flowchart-"] { opacity: 0.42; }
        g[id*="flowchart-${node}-"] { opacity: 1; }
        g[id*="flowchart-${node}-"] rect,
        g[id*="flowchart-${node}-"] polygon,
        g[id*="flowchart-${node}-"] circle {
          stroke: ${palette.core} !important;
          stroke-width: 3px !important;
          filter: drop-shadow(0 0 8px rgba(255,179,71,0.7));
        }
      </style>`
    : `<style>g[id*="flowchart-"] { opacity: 1; }</style>`;
  const marked = svg.replace(/<svg\b/, '<svg style="width:100%;height:100%;" preserveAspectRatio="xMidYMid meet"');
  const close = marked.indexOf(">");
  if (close === -1) {
    return style + marked;
  }
  return marked.slice(0, close + 1) + style + marked.slice(close + 1);
}

export const FlowPanel: React.FC<{
  src: string;
  flowNode: string | null;
  width?: number;
  height?: number;
}> = ({src, flowNode, width = 640, height = 320}) => {
  const [svg, setSvg] = useState<string | null>(null);
  const [handle] = useState(() => delayRender("flow-svg"));

  useEffect(() => {
    const url = src.startsWith("/") || src.startsWith("http") ? src : staticFile(src);
    fetch(url)
      .then((r) => {
        if (!r.ok) {
          throw new Error(`Failed to load flow SVG: ${url}`);
        }
        return r.text();
      })
      .then((text) => {
        setSvg(highlightSvg(text, flowNode));
        continueRender(handle);
      })
      .catch((err) => {
        console.error(err);
        setSvg(null);
        continueRender(handle);
      });
  }, [src, flowNode, handle]);

  return (
    <div
      style={{
        width,
        height,
        borderRadius: 16,
        border: `1px solid ${palette.hair}`,
        background: "rgba(7,7,10,0.55)",
        overflow: "hidden",
        padding: 12,
        boxSizing: "border-box",
      }}
    >
      {svg ? (
        <div
          style={{width: "100%", height: "100%"}}
          dangerouslySetInnerHTML={{__html: svg}}
        />
      ) : null}
    </div>
  );
};

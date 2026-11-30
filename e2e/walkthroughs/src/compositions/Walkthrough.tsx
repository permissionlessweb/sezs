import React from "react";
import {Sequence} from "remotion";
import type {Timeline} from "../types";
import {Stage} from "../components/Stage";
import {SceneView} from "../components/SceneView";
import "../fonts";

export type WalkthroughProps = {
  guideId: string;
  timeline: Timeline;
};

export const Walkthrough: React.FC<WalkthroughProps> = ({timeline}) => {
  return (
    <Stage>
      {timeline.scenes.map((scene) => (
        <Sequence
          key={scene.id}
          from={scene.startFrame}
          durationInFrames={scene.durationInFrames}
          name={scene.id}
        >
          <SceneView scene={scene} timeline={timeline} />
        </Sequence>
      ))}
    </Stage>
  );
};

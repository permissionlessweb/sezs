import React from "react";
import {Composition} from "remotion";
import {layout} from "./palette";
import {Walkthrough, type WalkthroughProps} from "./compositions/Walkthrough";
import {GUIDE_IDS, timelines} from "./timelines.generated";

// Compositions are generated from public/timelines/*.json, so adding a guide
// is `just guide-render GUIDE=<id>` and nothing else.
export const RemotionRoot: React.FC = () => (
  <>
    {GUIDE_IDS.map((guideId) => {
      const timeline = timelines[guideId];
      return (
        <Composition
          key={guideId}
          id={guideId}
          component={Walkthrough}
          width={layout.width}
          height={layout.height}
          fps={layout.fps}
          durationInFrames={Math.max(timeline.durationInFrames, layout.fps)}
          defaultProps={{guideId, timeline} satisfies WalkthroughProps}
        />
      );
    })}
  </>
);

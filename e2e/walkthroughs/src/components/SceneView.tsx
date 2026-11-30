import React from "react";
import {Audio, interpolate, spring, staticFile, useCurrentFrame, useVideoConfig} from "remotion";
import type {Scene, Timeline} from "../types";
import {layout} from "../palette";
import {TitleColumn} from "./TitleColumn";
import {WindowFrame} from "./WindowFrame";
import {PhoneFrame} from "./PhoneFrame";
import {PlaceholderCard} from "./PlaceholderCard";
import {EndCard} from "./EndCard";
import {FlowPanel} from "./FlowPanel";
import {Callout} from "./Callout";
import {Cursor} from "./Cursor";

const mediaOriginX = layout.leftWidth + 36;
const mediaOriginY = 90;
const stageRight = layout.rightWidth - 80;

export const SceneView: React.FC<{scene: Scene; timeline: Timeline}> = ({
  scene,
  timeline,
}) => {
  const frame = useCurrentFrame();
  const {fps} = useVideoConfig();
  const enter = spring({
    frame,
    fps,
    config: layout.spring,
    durationInFrames: Math.round(layout.moveSeconds * fps),
  });
  const audioSrc = scene.audioSrc
    ? scene.audioSrc.startsWith("/") || scene.audioSrc.startsWith("http")
      ? scene.audioSrc
      : staticFile(scene.audioSrc)
    : null;

  if (scene.layout === "endcard") {
    return (
      <>
        {audioSrc ? <Audio src={audioSrc} /> : null}
        <EndCard title={timeline.title} cta={timeline.cta || scene.subtitle} pills={timeline.featurePills} />
      </>
    );
  }

  return (
    <>
      {audioSrc ? <Audio src={audioSrc} /> : null}
      <TitleColumn
        kicker={timeline.title}
        title={sceneTitle(scene)}
        subtitle={scene.subtitle}
      >
        <FlowPanel src={timeline.flowSvgSrc} flowNode={scene.flowNode} width={620} height={300} />
      </TitleColumn>
      <div
        style={{
          position: "absolute",
          left: mediaOriginX,
          top: mediaOriginY,
          width: stageRight,
          height: layout.height - 160,
        }}
      >
        <Media scene={scene} guideId={timeline.guideId} enter={enter} />
      </div>
    </>
  );
};

function sceneTitle(scene: Scene): string {
  if (scene.role === "intro") {
    return scene.title;
  }
  if (scene.action && scene.action.length <= 42) {
    return scene.action;
  }
  return scene.title;
}

const Media: React.FC<{scene: Scene; guideId: string; enter: number}> = ({scene, guideId, enter}) => {
  const frame = useCurrentFrame();
  const comboT = interpolate(frame, [18, 40], [0, 1], {
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
  const slide = (1 - enter) * 48;

  if (scene.layout === "placeholder" || scene.layout === "title") {
    return (
      <div style={{transform: `translateY(${slide}px)`, display: "flex", justifyContent: "center"}}>
        <PlaceholderCard
          guideId={guideId}
          stepId={scene.id}
          action={scene.action || scene.title}
          gap={scene.gap}
          width={980}
          height={640}
        />
      </div>
    );
  }

  if (scene.layout === "combo" && scene.desktopSrc && scene.phoneSrc) {
    const deskWidth = interpolate(comboT, [0, 1], [980, 760]);
    const deskX = interpolate(comboT, [0, 1], [40, 0]);
    const phoneX = interpolate(comboT, [0, 1], [520, 0]);
    return (
      <div style={{position: "relative", height: "100%", width: "100%"}}>
        <div style={{position: "absolute", left: deskX, top: 40, transform: `translateY(${slide}px)`}}>
          <WindowFrame src={scene.desktopSrc} width={deskWidth} height={620} title={scene.action} />
          <Cursor width={deskWidth} height={620} />
        </div>
        <div
          style={{
            position: "absolute",
            right: 8 - phoneX,
            top: 40,
            opacity: interpolate(comboT, [0.15, 0.55], [0, 1], {
              extrapolateLeft: "clamp",
              extrapolateRight: "clamp",
            }),
            transform: `translateX(${(1 - comboT) * 80}px)`,
          }}
        >
          <PhoneFrame src={scene.phoneSrc} width={300} height={620} />
        </div>
        {scene.callout ? (
          <div style={{position: "absolute", left: 48, bottom: 16}}>
            <Callout text={scene.callout} />
          </div>
        ) : null}
      </div>
    );
  }

  if (scene.layout === "phone" && scene.phoneSrc) {
    return (
      <div style={{display: "flex", justifyContent: "center", transform: `translateY(${slide}px)`}}>
        <div style={{position: "relative"}}>
          <PhoneFrame src={scene.phoneSrc} width={360} height={740} />
          {scene.callout ? (
            <div style={{position: "absolute", left: 20, top: 80}}>
              <Callout text={scene.callout} />
            </div>
          ) : null}
        </div>
      </div>
    );
  }

  if (scene.desktopSrc) {
    return (
      <div style={{display: "flex", justifyContent: "center", transform: `translateY(${slide}px)`}}>
        <div style={{position: "relative"}}>
          <WindowFrame src={scene.desktopSrc} width={980} height={640} title={scene.action} />
          <Cursor width={980} height={640} />
          {scene.callout ? (
            <div style={{position: "absolute", left: 36, bottom: 28}}>
              <Callout text={scene.callout} />
            </div>
          ) : null}
        </div>
      </div>
    );
  }

  return (
    <div style={{transform: `translateY(${slide}px)`, display: "flex", justifyContent: "center"}}>
      <PlaceholderCard
        guideId={guideId}
        stepId={scene.id}
        action={scene.action || scene.title}
        gap={scene.gap}
      />
    </div>
  );
};

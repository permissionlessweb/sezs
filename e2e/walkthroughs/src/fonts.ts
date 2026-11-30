import {loadFont as loadFraunces} from "@remotion/google-fonts/Fraunces";
import {loadFont as loadOutfit} from "@remotion/google-fonts/Outfit";

const fraunces = loadFraunces("normal", {
  weights: ["400", "600"],
  subsets: ["latin"],
});
const outfit = loadOutfit("normal", {
  weights: ["400", "500"],
  subsets: ["latin"],
});

export const serif = fraunces.fontFamily;
export const sans = outfit.fontFamily;

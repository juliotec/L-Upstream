// The content module: the game's cutscene the scene in data/ends ends early.
import { declareEnds } from "longshot/cinematics/content";

declareEnds("data/ends/scene.json");
declareEnds("data/scenes/good/scene.json"); // (one with no `ends` declares nothing)

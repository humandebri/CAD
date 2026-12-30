import { expect, test } from "@playwright/test";
import { applyOrtho, offsetSide, signedLineOffset, translateEditorEntity } from "../../src/editor-geometry";

test("translation is reversible and leaves the source untouched", () => {
  const line = {schema_version:"0.3", type:"line", id:"test", layer:"0-1", p1:[0,0], p2:[10,0]};
  for (let dx = -50; dx <= 50; dx++) {
    const moved = translateEditorEntity(line, [dx, 10])!;
    expect(moved.p1).toEqual([dx, 10]);
    expect(translateEditorEntity(moved, [-dx, -10])).toEqual(line);
    expect(line.p1).toEqual([0,0]);
    const side = dx < 0 ? -1 : 1;
    expect(offsetSide(line, [5, dx])).toBe(side);
    expect(signedLineOffset([0,0], [10,0], [5,dx])).toBe(dx);
  }
});

test("orthographic projection is idempotent and prefers horizontal on ties", () => {
  for (const x of [-5, 0, 5]) for (const y of [-5, 0, 5]) {
    const projected = applyOrtho([x,y], [0,0], true);
    expect(projected).toEqual(Math.abs(x) >= Math.abs(y) ? [x,0] : [0,y]);
    expect(applyOrtho(projected, [0,0], true)).toEqual(projected);
  }
});

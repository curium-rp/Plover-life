// @ts-check
export const MASTER_KEYS = [
  // Number bar across the top (or split left/right)
  { id: "numberBar", type: "number", x: 0, y: 0, w: 286, h: 16, label: "#", lx: 143, ly: 12, bundle: "number", qwerty: "1/2" },

  // Left Bank (Upper & Lower)
  { id: "leftSUpper", type: "letter", x: 0, y: 20, w: 22, h: 26, label: "S", lx: 11, ly: 37, steno: "S-", qwerty: "Q" },
  { id: "leftSLower", type: "letter", x: 0, y: 50, w: 22, h: 26, label: "S", lx: 11, ly: 67, steno: "S-", qwerty: "A" },
  { id: "leftT", type: "letter", x: 25, y: 20, w: 22, h: 26, label: "T", lx: 36, ly: 37, steno: "T-", qwerty: "W" },
  { id: "leftK", type: "letter", x: 25, y: 50, w: 22, h: 26, label: "K", lx: 36, ly: 67, steno: "K-", qwerty: "S" },
  { id: "leftP", type: "letter", x: 50, y: 20, w: 22, h: 26, label: "P", lx: 61, ly: 37, steno: "P-", qwerty: "E" },
  { id: "leftW", type: "letter", x: 50, y: 50, w: 22, h: 26, label: "W", lx: 61, ly: 67, steno: "W-", qwerty: "D" },
  { id: "leftH", type: "letter", x: 75, y: 20, w: 22, h: 26, label: "H", lx: 86, ly: 37, steno: "H-", qwerty: "R" },
  { id: "leftR", type: "letter", x: 75, y: 50, w: 22, h: 26, label: "R", lx: 86, ly: 67, steno: "R-", qwerty: "F" },

  // Left Star Bundle (*1, *2 / STN_ST1, STN_ST2)
  { id: "leftStarUpper", type: "star", x: 100, y: 20, w: 22, h: 26, label: "*1", lx: 111, ly: 37, bundle: "leftStar", steno: "*", qwerty: "T" },
  { id: "leftStarLower", type: "star", x: 100, y: 50, w: 22, h: 26, label: "*2", lx: 111, ly: 67, bundle: "leftStar", steno: "*", qwerty: "G" },

  // Left Thumbs (A, O)
  { id: "leftA", type: "thumb", x: 62, y: 80, w: 22, h: 26, label: "A", lx: 73, ly: 97, steno: "A-", qwerty: "C" },
  { id: "leftO", type: "thumb", x: 87, y: 80, w: 22, h: 26, label: "O", lx: 98, ly: 97, steno: "O-", qwerty: "V" },

  // Right Star Bundle (*3, *4 / STN_ST3, STN_ST4)
  { id: "rightStarUpper", type: "star", x: 140, y: 20, w: 22, h: 26, label: "*3", lx: 151, ly: 37, bundle: "rightStar", steno: "*", qwerty: "Y" },
  { id: "rightStarLower", type: "star", x: 140, y: 50, w: 22, h: 26, label: "*4", lx: 151, ly: 67, bundle: "rightStar", steno: "*", qwerty: "H" },

  // Right Thumbs (E, U)
  { id: "rightE", type: "thumb", x: 153, y: 80, w: 22, h: 26, label: "E", lx: 164, ly: 97, steno: "-E", qwerty: "N" },
  { id: "rightU", type: "thumb", x: 178, y: 80, w: 22, h: 26, label: "U", lx: 189, ly: 97, steno: "-U", qwerty: "M" },

  // Right Bank (Upper & Lower)
  { id: "rightF", type: "letter", x: 165, y: 20, w: 22, h: 26, label: "F", lx: 176, ly: 37, steno: "-F", qwerty: "U" },
  { id: "rightR", type: "letter", x: 165, y: 50, w: 22, h: 26, label: "R", lx: 176, ly: 67, steno: "-R", qwerty: "J" },
  { id: "rightP", type: "letter", x: 190, y: 20, w: 22, h: 26, label: "P", lx: 201, ly: 37, steno: "-P", qwerty: "I" },
  { id: "rightB", type: "letter", x: 190, y: 50, w: 22, h: 26, label: "B", lx: 201, ly: 67, steno: "-B", qwerty: "K" },
  { id: "rightL", type: "letter", x: 215, y: 20, w: 22, h: 26, label: "L", lx: 226, ly: 37, steno: "-L", qwerty: "O" },
  { id: "rightG", type: "letter", x: 215, y: 50, w: 22, h: 26, label: "G", lx: 226, ly: 67, steno: "-G", qwerty: "L" },
  { id: "rightT", type: "letter", x: 240, y: 20, w: 22, h: 26, label: "T", lx: 251, ly: 37, steno: "-T", qwerty: "P" },
  { id: "rightS", type: "letter", x: 240, y: 50, w: 22, h: 26, label: "S", lx: 251, ly: 67, steno: "-S", qwerty: ";" },
  { id: "rightD", type: "letter", x: 264, y: 20, w: 22, h: 26, label: "D", lx: 275, ly: 37, steno: "-D", qwerty: "[" },
  { id: "rightZ", type: "letter", x: 264, y: 50, w: 22, h: 26, label: "Z", lx: 275, ly: 67, steno: "-Z", qwerty: "'" },
];


/**
 * Maps physical QWERTY key labels → MASTER_KEYS keyId (Silakka54 _QSTENO layer)
 */

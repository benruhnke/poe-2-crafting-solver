-- Modifier database. Generated from resources/*_mods_poe2db.tsv by `moddb build`; never edit it by hand.

CREATE TABLE source (
    id     INTEGER PRIMARY KEY,
    file   TEXT NOT NULL UNIQUE,
    notes  TEXT NOT NULL            -- the comment lines at the top of the file (origin, fetch date, caveats)
);

CREATE TABLE item_class (
    id     INTEGER PRIMARY KEY,
    name   TEXT NOT NULL UNIQUE     -- from the file name, e.g. 'crossbow'
);

-- One modifier tier. Rows are shared between item classes when everything but the weight is identical.
CREATE TABLE modifier (
    id       INTEGER PRIMARY KEY,
    section  TEXT NOT NULL,         -- PoE2DB section: normal, desecrated, essence, perfect_essence, corrupted
    side     TEXT NOT NULL CHECK (side IN ('prefix', 'suffix', 'implicit')),
    family   TEXT NOT NULL,         -- as on PoE2DB; several families are joined with '+'
    level    INTEGER NOT NULL,      -- modifier level
    name     TEXT NOT NULL,         -- affix name; for essences the currency, for corruptions the internal id
    stat     TEXT NOT NULL,
    lich     TEXT,                  -- desecrated only: Amanamu, Kurgal or Ulaman
    UNIQUE (section, side, family, level, name, stat)
);

-- Single families of each modifier: two modifiers sharing one cannot be on the same item.
CREATE TABLE modifier_family (
    modifier_id INTEGER NOT NULL REFERENCES modifier(id),
    family      TEXT NOT NULL,
    PRIMARY KEY (modifier_id, family)
) WITHOUT ROWID;

CREATE TABLE modifier_tag (
    modifier_id INTEGER NOT NULL REFERENCES modifier(id),
    tag         TEXT NOT NULL,
    PRIMARY KEY (modifier_id, tag)
) WITHOUT ROWID;
CREATE INDEX modifier_tag_by_tag ON modifier_tag (tag);

-- Which modifiers an item class can have, and how often they roll there.
CREATE TABLE class_modifier (
    item_class_id INTEGER NOT NULL REFERENCES item_class(id),
    modifier_id   INTEGER NOT NULL REFERENCES modifier(id),
    weight        REAL NOT NULL,    -- raw PoE2DB value
    weight_known  INTEGER NOT NULL, -- 0 = placeholder (PoE2DB value 0 or 1), not a real weight
    source_id     INTEGER NOT NULL REFERENCES source(id),
    PRIMARY KEY (item_class_id, modifier_id)
) WITHOUT ROWID;

-- Everything joined, for ad-hoc queries.
CREATE VIEW mods AS
SELECT c.name AS class, m.section, m.side, m.family, m.level, cm.weight, cm.weight_known,
       m.name, m.stat, m.lich,
       (SELECT group_concat(tag, '|') FROM modifier_tag t WHERE t.modifier_id = m.id) AS tags,
       m.id AS modifier_id
FROM class_modifier cm
JOIN item_class c ON c.id = cm.item_class_id
JOIN modifier m ON m.id = cm.modifier_id;

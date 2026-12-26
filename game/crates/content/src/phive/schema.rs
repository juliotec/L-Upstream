//! The Havok 2025.2 classes a static compound's shape tagfile describes (its TYPE section): the type list, each
//! type's body and the type hashes, in the order the game's files write them. Class layouts of Havok's reflection:
//! the description of the data, written out by `tagfile::types`.

/// A type: its name and template parameters (a `t` parameter's value a type's index, a `v` one's a number).
pub(super) const TYPES: &[(&str, &[(&str, u64)])] = &[
    /*  1 */ ("hknpCompoundShape", &[]),
    /*  2 */ ("hknpShape", &[]),
    /*  3 */ ("hkFreeListRelArray", &[("tVALUE_TYPE", 4), ("vGROWTH", 8)]),
    /*  4 */ ("hknpShapeInstance", &[]),
    /*  5 */ ("hkcdSimdTreeNamespace::hkcdSimdTree", &[("tStorage", 6)]),
    /*  6 */ ("hkcdSimdTreeNamespace::RelArrayStorage", &[("tNode", 7)]),
    /*  7 */ ("hkcdSimdTreeNamespace::Node", &[]),
    /*  8 */ ("int", &[]),
    /*  9 */ ("bool", &[]),
    /* 10 */ ("hkHalf16", &[]),
    /* 11 */ ("hkAabbFloat3", &[]),
    /* 12 */ ("hkRelArray", &[("tT", 13)]),
    /* 13 */ ("hknpCompoundShape::VelocityInfo", &[]),
    /* 14 */ ("hknpShapeSignals", &[]),
    /* 15 */ ("hkUint32", &[]),
    /* 16 */ ("hkReferencedObject", &[]),
    /* 17 */ ("hkEnum", &[("tENUM", 18), ("tSTORAGE", 19)]),
    /* 18 */ ("hknpShapeType::Enum", &[]),
    /* 19 */ ("hkUint8", &[]),
    /* 20 */ ("hkEnum", &[("tENUM", 21), ("tSTORAGE", 19)]),
    /* 21 */ ("hknpCollisionDispatchType::Enum", &[]),
    /* 22 */ ("hkFlags", &[("tBITS", 23), ("tSTORAGE", 24)]),
    /* 23 */ ("hknpShape::FlagsEnum", &[]),
    /* 24 */ ("hkUint16", &[]),
    /* 25 */ ("hknpShapeProperties", &[]),
    /* 26 */ ("hkUint64", &[]),
    /* 27 */ ("hkFreeListArray", &[("tVALUE_TYPE", 4), ("vGROWTH", 8), ("tSTORAGE", 28)]),
    /* 28 */ ("hkFreeListRelArrayStorage", &[("tVALUE_TYPE", 4)]),
    /* 29 */ ("hkInt16", &[]),
    /* 30 */ ("hkFloat3Pair", &[]),
    /* 31 */ ("hkInt64", &[]),
    /* 32 */ ("T*", &[("tT", 33)]),
    /* 33 */ ("hkReflect::Detail::Opaque", &[]),
    /* 34 */ ("unsigned int", &[]),
    /* 35 */ ("hkBaseObject", &[]),
    /* 36 */ ("hkUlong", &[]),
    /* 37 */ ("unsigned char", &[]),
    /* 38 */ ("hkRelArray", &[("tT", 39)]),
    /* 39 */ ("hknpShapeProperties::Entry", &[]),
    /* 40 */ ("unsigned long long", &[]),
    /* 41 */ ("hkInt32", &[]),
    /* 42 */ ("hkRelArray", &[("tT", 7)]),
    /* 43 */ ("short", &[]),
    /* 44 */ ("float", &[]),
    /* 45 */ ("long long", &[]),
    /* 46 */ ("unsigned short", &[]),
    /* 47 */ ("hkRelArray", &[("tT", 48)]),
    /* 48 */ ("hkFreeListArrayElement", &[("tVALUE_TYPE", 4)]),
    /* 49 */ ("hkQuaternion", &[]),
    /* 50 */ ("hkFloat3", &[]),
    /* 51 */ ("hkRelPtr", &[("tT", 2)]),
    /* 52 */ ("hkQuaternionf", &[]),
    /* 53 */ ("hkVector4f", &[]),
    /* 54 */ ("hkcdFourAabb", &[]),
    /* 55 */ ("T[N]", &[("tT", 15), ("vN", 4)]),
    /* 56 */ ("T[N]", &[("tT", 19), ("vN", 4)]),
    /* 57 */ ("hkFlags", &[("tBITS", 58), ("tSTORAGE", 37)]),
    /* 58 */ ("hkcdSimdTreeNamespace::Node::FlagsEnum", &[]),
    /* 59 */ ("hkVector4", &[]),
    /* 60 */ ("hknpMeshShape", &[]),
    /* 61 */ ("hknpMeshShapeVertexConversionUtil", &[]),
    /* 62 */ ("hkRelArrayView", &[("tT", 63), ("tOFFSET_TYPE", 8)]),
    /* 63 */ ("hknpMeshShape::ShapeTagTableEntry", &[]),
    /* 64 */ ("hkRelArrayView", &[("tT", 65), ("tOFFSET_TYPE", 8)]),
    /* 65 */ ("hknpMeshShape::GeometrySection", &[]),
    /* 66 */ ("hkRelPtr", &[("tT", 67)]),
    /* 67 */ ("hknpMeshShapePrimitiveMapping", &[]),
    /* 68 */ ("hkRelArrayView", &[("tT", 69), ("tOFFSET_TYPE", 8)]),
    /* 69 */ ("hknpAabb8TreeNode", &[]),
    /* 70 */ ("hkRelArrayView", &[("tT", 71), ("tOFFSET_TYPE", 8)]),
    /* 71 */ ("hknpMeshShape::GeometrySection::Primitive", &[]),
    /* 72 */ ("hkRelArrayView", &[("tT", 19), ("tOFFSET_TYPE", 8)]),
    /* 73 */ ("T[N]", &[("tT", 15), ("vN", 3)]),
    /* 74 */ ("T[N]", &[("tT", 29), ("vN", 3)]),
    /* 75 */ ("hknpTransposedFourAabbs8", &[]),
];

/// A type's body: (type, parent, which parts follow (1 format, 2 subtype, 4 version, 8 size and alignment,
/// 16 type flags, 32 members, 64 interfaces), format, subtype, version, size, alignment, type flags, the members'
/// count word, members (name, flags, offset, type), interfaces (type, value)), in the file's order.
#[allow(clippy::type_complexity, reason = "one row a type, as the file writes it")]
pub(super) type Body =
    (u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, &'static [(&'static str, u64, u64, u64)], &'static [(u64, u64)]);
pub(super) const BODIES: &[Body] = &[
    (
        1,
        2,
        0x2d,
        0x7,
        0,
        12,
        184,
        8,
        0x0,
        0xb,
        &[
            ("instances", 0x22, 56, 3),
            ("simdTree", 0x22, 80, 5),
            ("estimatedNumShapeKeys", 0x22, 112, 8),
            ("isMutable", 0x22, 116, 9),
            ("enableSAH3", 0x22, 117, 9),
            ("boundingRadius", 0x22, 118, 10),
            ("aabb", 0x22, 120, 11),
            ("instanceVelocities", 0x22, 144, 12),
            ("mutationSignals", 0x23, 160, 14),
            ("shapeTagCodecInfo", 0x22, 176, 15),
            ("padding", 0x22, 180, 15),
        ],
        &[],
    ), // hknpCompoundShape
    (
        2,
        16,
        0x2d,
        0x7,
        0,
        13,
        56,
        8,
        0x0,
        0x6,
        &[
            ("type", 0x22, 24, 17),
            ("dispatchType", 0x22, 25, 20),
            ("flags", 0x22, 26, 22),
            ("numShapeKeyBits", 0x22, 28, 19),
            ("properties", 0x22, 32, 25),
            ("userData", 0x20, 48, 26),
        ],
        &[],
    ), // hknpShape
    (3, 27, 0x39, 0x7, 0, 0, 24, 8, 0x10, 0x0, &[], &[]), // hkFreeListRelArray
    (
        5,
        6,
        0x2d,
        0x7,
        0,
        2,
        32,
        8,
        0x0,
        0x4,
        &[
            ("root", 0x20, 16, 15),
            ("firstFreeIndex", 0x20, 20, 15),
            ("firstDeferredFreeIndex", 0x20, 24, 15),
            ("isCompact", 0x20, 28, 9),
        ],
        &[],
    ), // hkcdSimdTreeNamespace::hkcdSimdTree
    (8, 0, 0x9, 0x8204, 0, 0, 4, 4, 0x0, 0x0, &[], &[]),  // int
    (9, 0, 0x9, 0x2002, 0, 0, 1, 1, 0x0, 0x0, &[], &[]),  // bool
    (10, 0, 0x29, 0x74605, 0, 0, 2, 2, 0x0, 0x1, &[("value", 0x22, 0, 29)], &[]), // hkHalf16
    (11, 0, 0x29, 0x7, 0, 0, 24, 4, 0x0, 0x1, &[("minMax", 0x20, 0, 30)], &[]), // hkAabbFloat3
    (
        12,
        0,
        0x3b,
        0x8,
        13,
        0,
        16,
        8,
        0x2000,
        0x3,
        &[("offset", 0x22, 0, 31), ("size", 0x22, 8, 8), ("capacityAndFlags", 0x22, 12, 8)],
        &[],
    ), // hkRelArray
    (14, 0, 0x29, 0x7, 0, 0, 16, 8, 0x0, 0x2, &[("shapeMutated", 0x21, 0, 32), ("shapeDestroyed", 0x21, 8, 32)], &[]), // hknpShapeSignals
    (15, 34, 0x0, 0x0, 0, 0, 0, 0, 0x0, 0x0, &[], &[]), // hkUint32
    (16, 35, 0x2d, 0x7, 0, 4, 24, 8, 0x0, 0x2, &[("sizeAndFlags", 0x25, 8, 36), ("refCount", 0x25, 16, 36)], &[]), // hkReferencedObject
    (17, 0, 0x29, 0x2004, 0, 0, 1, 1, 0x0, 0x1, &[("storage", 0x20, 0, 19)], &[]), // hkEnum
    (20, 0, 0x29, 0x2004, 0, 0, 1, 1, 0x0, 0x1, &[("storage", 0x20, 0, 19)], &[]), // hkEnum
    (22, 0, 0x29, 0x4004, 0, 0, 2, 2, 0x0, 0x1, &[("storage", 0x22, 0, 24)], &[]), // hkFlags
    (19, 37, 0x0, 0x0, 0, 0, 0, 0, 0x0, 0x0, &[], &[]),                            // hkUint8
    (25, 0, 0x29, 0x7, 0, 0, 16, 8, 0x0, 0x1, &[("properties", 0x22, 0, 38)], &[]), // hknpShapeProperties
    (26, 40, 0x0, 0x0, 0, 0, 0, 0, 0x0, 0x0, &[], &[]),                            // hkUint64
    (
        27,
        0,
        0x2d,
        0x7,
        0,
        3,
        24,
        8,
        0x0,
        0x3,
        &[("elements", 0x22, 0, 28), ("firstFree", 0x22, 16, 41), ("numAllocated", 0x22, 20, 15)],
        &[],
    ), // hkFreeListArray
    (6, 0, 0x2d, 0x7, 0, 1, 16, 8, 0x0, 0x1, &[("nodes", 0x20, 0, 42)], &[]), // hkcdSimdTreeNamespace::RelArrayStorage
    (29, 43, 0x0, 0x0, 0, 0, 0, 0, 0x0, 0x0, &[], &[]),                       // hkInt16
    (
        30,
        0,
        0x29,
        0x7,
        0,
        0,
        24,
        4,
        0x0,
        0x6,
        &[
            ("secX", 0x20, 0, 44),
            ("secY", 0x20, 4, 44),
            ("secZ", 0x20, 8, 44),
            ("firstZ", 0x20, 12, 44),
            ("firstX", 0x20, 16, 44),
            ("firstY", 0x20, 20, 44),
        ],
        &[],
    ), // hkFloat3Pair
    (31, 45, 0x0, 0x0, 0, 0, 0, 0, 0x0, 0x0, &[], &[]),                       // hkInt64
    (32, 0, 0x1b, 0x6, 33, 0, 8, 8, 0x40, 0x0, &[], &[]),                     // T*
    (34, 0, 0x9, 0x8004, 0, 0, 4, 4, 0x0, 0x0, &[], &[]),                     // unsigned int
    (35, 0, 0x39, 0x7, 0, 0, 8, 8, 0x90, 0x0, &[], &[]),                      // hkBaseObject
    (36, 40, 0x0, 0x0, 0, 0, 0, 0, 0x0, 0x0, &[], &[]),                       // hkUlong
    (24, 46, 0x0, 0x0, 0, 0, 0, 0, 0x0, 0x0, &[], &[]),                       // hkUint16
    (37, 0, 0x9, 0x2004, 0, 0, 1, 1, 0x0, 0x0, &[], &[]),                     // unsigned char
    (
        38,
        0,
        0x3b,
        0x8,
        39,
        0,
        16,
        8,
        0x2000,
        0x3,
        &[("offset", 0x22, 0, 31), ("size", 0x22, 8, 8), ("capacityAndFlags", 0x22, 12, 8)],
        &[],
    ), // hkRelArray
    (40, 0, 0x9, 0x10004, 0, 0, 8, 8, 0x0, 0x0, &[], &[]),                    // unsigned long long
    (28, 47, 0x1b, 0x8, 48, 0, 16, 8, 0x2000, 0x0, &[], &[]),                 // hkFreeListRelArrayStorage
    (41, 8, 0x0, 0x0, 0, 0, 0, 0, 0x0, 0x0, &[], &[]),                        // hkInt32
    (
        42,
        0,
        0x3b,
        0x8,
        7,
        0,
        16,
        8,
        0x2000,
        0x3,
        &[("offset", 0x22, 0, 31), ("size", 0x22, 8, 8), ("capacityAndFlags", 0x22, 12, 8)],
        &[],
    ), // hkRelArray
    (43, 0, 0x9, 0x4204, 0, 0, 2, 2, 0x0, 0x0, &[], &[]),                     // short
    (44, 0, 0x9, 0x174605, 0, 0, 4, 4, 0x0, 0x0, &[], &[]),                   // float
    (45, 0, 0x9, 0x10204, 0, 0, 8, 8, 0x0, 0x0, &[], &[]),                    // long long
    (46, 0, 0x9, 0x4004, 0, 0, 2, 2, 0x0, 0x0, &[], &[]),                     // unsigned short
    (
        47,
        0,
        0x3b,
        0x8,
        48,
        0,
        16,
        8,
        0x2000,
        0x3,
        &[("offset", 0x22, 0, 31), ("size", 0x22, 8, 8), ("capacityAndFlags", 0x22, 12, 8)],
        &[],
    ), // hkRelArray
    (48, 4, 0x4, 0x0, 0, 6, 0, 0, 0x0, 0x0, &[], &[]),                        // hkFreeListArrayElement
    (
        4,
        0,
        0x2d,
        0x7,
        0,
        6,
        64,
        16,
        0x0,
        0x8,
        &[
            ("rotation", 0x22, 0, 49),
            ("translation", 0x22, 16, 50),
            ("leafIdAndFlags", 0x22, 28, 15),
            ("scale", 0x22, 32, 50),
            ("shapeTag", 0x22, 44, 24),
            ("padding2", 0x22, 46, 24),
            ("shape", 0x22, 48, 51),
            ("userData", 0x22, 56, 26),
        ],
        &[],
    ), // hknpShapeInstance
    (49, 52, 0x0, 0x0, 0, 0, 0, 0, 0x0, 0x0, &[], &[]),                       // hkQuaternion
    (50, 0, 0x29, 0x7, 0, 0, 12, 4, 0x0, 0x3, &[("x", 0x20, 0, 44), ("y", 0x20, 4, 44), ("z", 0x20, 8, 44)], &[]), // hkFloat3
    (51, 0, 0x3b, 0x6, 2, 0, 8, 8, 0x2000, 0x1, &[("offset", 0x22, 0, 31)], &[]), // hkRelPtr
    (52, 0, 0x2b, 0x428, 44, 0, 16, 16, 0x0, 0x1, &[("vec", 0x20, 0, 53)], &[]),  // hkQuaternionf
    (53, 0, 0xb, 0x428, 44, 0, 16, 16400, 0x0, 0x0, &[], &[]),                    // hkVector4f
    (
        7,
        54,
        0x2d,
        0x7,
        0,
        1,
        128,
        16,
        0x0,
        0x8,
        &[
            ("data", 0x20, 96, 55),
            ("filterMasks", 0x20, 112, 56),
            ("flags", 0x20, 116, 57),
            ("maxDepth", 0x20, 117, 19),
            ("splittingAxisCache", 0x20, 118, 19),
            ("numAddRemoveOperationsSinceLastRebalance", 0x20, 119, 19),
            ("parent", 0x20, 120, 15),
            ("numLeaves", 0x20, 124, 15),
        ],
        &[],
    ), // hkcdSimdTreeNamespace::Node
    (
        54,
        0,
        0x29,
        0x7,
        0,
        0,
        96,
        16,
        0x0,
        0x6,
        &[
            ("lx", 0x20, 0, 59),
            ("hx", 0x20, 16, 59),
            ("ly", 0x20, 32, 59),
            ("hy", 0x20, 48, 59),
            ("lz", 0x20, 64, 59),
            ("hz", 0x20, 80, 59),
        ],
        &[],
    ), // hkcdFourAabb
    (55, 0, 0xb, 0x428, 15, 0, 16, 4, 0x0, 0x0, &[], &[]),                        // T[N]
    (56, 0, 0xb, 0x428, 19, 0, 4, 1, 0x0, 0x0, &[], &[]),                         // T[N]
    (57, 0, 0x29, 0x2004, 0, 0, 1, 1, 0x0, 0x1, &[("storage", 0x22, 0, 37)], &[]), // hkFlags
    (59, 53, 0x0, 0x0, 0, 0, 0, 0, 0x0, 0x0, &[], &[]),                           // hkVector4
    (
        60,
        2,
        0x2d,
        0x7,
        0,
        4,
        160,
        16,
        0x0,
        0x6,
        &[
            ("shapeTagCodecInfo", 0x20, 56, 15),
            ("vertexConversionUtil", 0x20, 64, 61),
            ("shapeTagTable", 0x20, 96, 62),
            ("topLevelTree", 0x20, 104, 5),
            ("geometrySections", 0x20, 136, 64),
            ("primitiveMapping", 0x20, 144, 66),
        ],
        &[],
    ), // hknpMeshShape
    (61, 0, 0x29, 0x7, 0, 0, 32, 16, 0x0, 0x2, &[("bitScale16", 0x20, 0, 59), ("bitScale16Inv", 0x20, 16, 59)], &[]), // hknpMeshShapeVertexConversionUtil
    (62, 0, 0x3b, 0x8, 63, 0, 8, 4, 0x2000, 0x2, &[("offset", 0x22, 0, 8), ("size", 0x22, 4, 8)], &[]), // hkRelArrayView
    (64, 0, 0x3b, 0x8, 65, 0, 8, 4, 0x2000, 0x2, &[("offset", 0x22, 0, 8), ("size", 0x22, 4, 8)], &[]), // hkRelArrayView
    (66, 0, 0x3b, 0x6, 67, 0, 8, 8, 0x2000, 0x1, &[("offset", 0x22, 0, 31)], &[]),                      // hkRelPtr
    (63, 0, 0x29, 0x7, 0, 0, 8, 4, 0x0, 0x2, &[("meshPrimitiveKey", 0x20, 0, 15), ("shapeTag", 0x20, 4, 24)], &[]), // hknpMeshShape::ShapeTagTableEntry
    (
        65,
        0,
        0x2d,
        0x7,
        0,
        1,
        64,
        4,
        0x0,
        0x7,
        &[
            ("sectionBvh", 0x20, 0, 68),
            ("primitives", 0x20, 8, 70),
            ("vertexBuffer", 0x20, 16, 72),
            ("interiorPrimitiveBitField", 0x20, 24, 72),
            ("sectionOffset", 0x20, 32, 73),
            ("bitScale8Inv", 0x20, 44, 50),
            ("bitOffset", 0x20, 56, 74),
        ],
        &[],
    ), // hknpMeshShape::GeometrySection
    (68, 0, 0x3b, 0x8, 69, 0, 8, 4, 0x2000, 0x2, &[("offset", 0x22, 0, 8), ("size", 0x22, 4, 8)], &[]), // hkRelArrayView
    (70, 0, 0x3b, 0x8, 71, 0, 8, 4, 0x2000, 0x2, &[("offset", 0x22, 0, 8), ("size", 0x22, 4, 8)], &[]), // hkRelArrayView
    (72, 0, 0x3b, 0x8, 19, 0, 8, 4, 0x2000, 0x2, &[("offset", 0x22, 0, 8), ("size", 0x22, 4, 8)], &[]), // hkRelArrayView
    (73, 0, 0xb, 0x328, 15, 0, 12, 4, 0x0, 0x0, &[], &[]),                                              // T[N]
    (74, 0, 0xb, 0x328, 29, 0, 6, 2, 0x0, 0x0, &[], &[]),                                               // T[N]
    (69, 75, 0x29, 0x7, 0, 0, 28, 4, 0x0, 0x1, &[("data", 0x20, 24, 56)], &[]), // hknpAabb8TreeNode
    (
        75,
        0,
        0x29,
        0x7,
        0,
        0,
        24,
        4,
        0x0,
        0x6,
        &[
            ("lx", 0x20, 0, 15),
            ("hx", 0x20, 4, 15),
            ("ly", 0x20, 8, 15),
            ("hy", 0x20, 12, 15),
            ("lz", 0x20, 16, 15),
            ("hz", 0x20, 20, 15),
        ],
        &[],
    ), // hknpTransposedFourAabbs8
    (
        71,
        0,
        0x29,
        0x7,
        0,
        0,
        4,
        1,
        0x0,
        0x4,
        &[("aId", 0x20, 0, 19), ("bId", 0x20, 1, 19), ("cId", 0x20, 2, 19), ("dId", 0x20, 3, 19)],
        &[],
    ), // hknpMeshShape::GeometrySection::Primitive
];

/// The type hashes the file carries: (type, hash).
pub(super) const HASHES: &[(u64, u32)] = &[
    (1, 0xe1f92204),
    (48, 0x5415c17b),
    (7, 0xa5487950),
    (60, 0x9148566a),
    (63, 0x86242bcf),
    (65, 0x66ba9d5a),
    (69, 0xd075c85d),
    (71, 0x0dee5974),
    (19, 0xddd4337b),
];

/// The length of the (zero) type pointer table.
pub(super) const POINTERS: usize = 576;

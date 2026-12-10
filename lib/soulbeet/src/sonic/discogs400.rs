//! Static Discogs-400 style and parent-genre lookup table derived from the official
//! Essentia UPF `discogs-effnet-bsdynamic-1.json` class taxonomy (400 classes).

const DISCOGS_400_STYLES: [&str; 400] = [
    "Boogie Woogie", // 0
    "Chicago Blues", // 1
    "Country Blues", // 2
    "Delta Blues", // 3
    "Electric Blues", // 4
    "Harmonica Blues", // 5
    "Jump Blues", // 6
    "Louisiana Blues", // 7
    "Modern Electric Blues", // 8
    "Piano Blues", // 9
    "Rhythm & Blues", // 10
    "Texas Blues", // 11
    "Brass Band", // 12
    "Marches", // 13
    "Military", // 14
    "Educational", // 15
    "Nursery Rhymes", // 16
    "Story", // 17
    "Baroque", // 18
    "Choral", // 19
    "Classical", // 20
    "Contemporary", // 21
    "Impressionist", // 22
    "Medieval", // 23
    "Modern", // 24
    "Neo-Classical", // 25
    "Neo-Romantic", // 26
    "Opera", // 27
    "Post-Modern", // 28
    "Renaissance", // 29
    "Romantic", // 30
    "Abstract", // 31
    "Acid", // 32
    "Acid House", // 33
    "Acid Jazz", // 34
    "Ambient", // 35
    "Bassline", // 36
    "Beatdown", // 37
    "Berlin-School", // 38
    "Big Beat", // 39
    "Bleep", // 40
    "Breakbeat", // 41
    "Breakcore", // 42
    "Breaks", // 43
    "Broken Beat", // 44
    "Chillwave", // 45
    "Chiptune", // 46
    "Dance-pop", // 47
    "Dark Ambient", // 48
    "Darkwave", // 49
    "Deep House", // 50
    "Deep Techno", // 51
    "Disco", // 52
    "Disco Polo", // 53
    "Donk", // 54
    "Downtempo", // 55
    "Drone", // 56
    "Drum n Bass", // 57
    "Dub", // 58
    "Dub Techno", // 59
    "Dubstep", // 60
    "Dungeon Synth", // 61
    "EBM", // 62
    "Electro", // 63
    "Electro House", // 64
    "Electroclash", // 65
    "Euro House", // 66
    "Euro-Disco", // 67
    "Eurobeat", // 68
    "Eurodance", // 69
    "Experimental", // 70
    "Freestyle", // 71
    "Future Jazz", // 72
    "Gabber", // 73
    "Garage House", // 74
    "Ghetto", // 75
    "Ghetto House", // 76
    "Glitch", // 77
    "Goa Trance", // 78
    "Grime", // 79
    "Halftime", // 80
    "Hands Up", // 81
    "Happy Hardcore", // 82
    "Hard House", // 83
    "Hard Techno", // 84
    "Hard Trance", // 85
    "Hardcore", // 86
    "Hardstyle", // 87
    "Hi NRG", // 88
    "Hip Hop", // 89
    "Hip-House", // 90
    "House", // 91
    "IDM", // 92
    "Illbient", // 93
    "Industrial", // 94
    "Italo House", // 95
    "Italo-Disco", // 96
    "Italodance", // 97
    "Jazzdance", // 98
    "Juke", // 99
    "Jumpstyle", // 100
    "Jungle", // 101
    "Latin", // 102
    "Leftfield", // 103
    "Makina", // 104
    "Minimal", // 105
    "Minimal Techno", // 106
    "Modern Classical", // 107
    "Musique Concrète", // 108
    "Neofolk", // 109
    "New Age", // 110
    "New Beat", // 111
    "New Wave", // 112
    "Noise", // 113
    "Nu-Disco", // 114
    "Power Electronics", // 115
    "Progressive Breaks", // 116
    "Progressive House", // 117
    "Progressive Trance", // 118
    "Psy-Trance", // 119
    "Rhythmic Noise", // 120
    "Schranz", // 121
    "Sound Collage", // 122
    "Speed Garage", // 123
    "Speedcore", // 124
    "Synth-pop", // 125
    "Synthwave", // 126
    "Tech House", // 127
    "Tech Trance", // 128
    "Techno", // 129
    "Trance", // 130
    "Tribal", // 131
    "Tribal House", // 132
    "Trip Hop", // 133
    "Tropical House", // 134
    "UK Garage", // 135
    "Vaporwave", // 136
    "African", // 137
    "Bluegrass", // 138
    "Cajun", // 139
    "Canzone Napoletana", // 140
    "Catalan Music", // 141
    "Celtic", // 142
    "Country", // 143
    "Fado", // 144
    "Flamenco", // 145
    "Folk", // 146
    "Gospel", // 147
    "Highlife", // 148
    "Hillbilly", // 149
    "Hindustani", // 150
    "Honky Tonk", // 151
    "Indian Classical", // 152
    "Laïkó", // 153
    "Nordic", // 154
    "Pacific", // 155
    "Polka", // 156
    "Raï", // 157
    "Romani", // 158
    "Soukous", // 159
    "Séga", // 160
    "Volksmusik", // 161
    "Zouk", // 162
    "Éntekhno", // 163
    "Afrobeat", // 164
    "Boogie", // 165
    "Contemporary R&B", // 166
    "Disco", // 167
    "Free Funk", // 168
    "Funk", // 169
    "Gospel", // 170
    "Neo Soul", // 171
    "New Jack Swing", // 172
    "P.Funk", // 173
    "Psychedelic", // 174
    "Rhythm & Blues", // 175
    "Soul", // 176
    "Swingbeat", // 177
    "UK Street Soul", // 178
    "Bass Music", // 179
    "Boom Bap", // 180
    "Bounce", // 181
    "Britcore", // 182
    "Cloud Rap", // 183
    "Conscious", // 184
    "Crunk", // 185
    "Cut-up/DJ", // 186
    "DJ Battle Tool", // 187
    "Electro", // 188
    "G-Funk", // 189
    "Gangsta", // 190
    "Grime", // 191
    "Hardcore Hip-Hop", // 192
    "Horrorcore", // 193
    "Instrumental", // 194
    "Jazzy Hip-Hop", // 195
    "Miami Bass", // 196
    "Pop Rap", // 197
    "Ragga HipHop", // 198
    "RnB/Swing", // 199
    "Screw", // 200
    "Thug Rap", // 201
    "Trap", // 202
    "Trip Hop", // 203
    "Turntablism", // 204
    "Afro-Cuban Jazz", // 205
    "Afrobeat", // 206
    "Avant-garde Jazz", // 207
    "Big Band", // 208
    "Bop", // 209
    "Bossa Nova", // 210
    "Contemporary Jazz", // 211
    "Cool Jazz", // 212
    "Dixieland", // 213
    "Easy Listening", // 214
    "Free Improvisation", // 215
    "Free Jazz", // 216
    "Fusion", // 217
    "Gypsy Jazz", // 218
    "Hard Bop", // 219
    "Jazz-Funk", // 220
    "Jazz-Rock", // 221
    "Latin Jazz", // 222
    "Modal", // 223
    "Post Bop", // 224
    "Ragtime", // 225
    "Smooth Jazz", // 226
    "Soul-Jazz", // 227
    "Space-Age", // 228
    "Swing", // 229
    "Afro-Cuban", // 230
    "Baião", // 231
    "Batucada", // 232
    "Beguine", // 233
    "Bolero", // 234
    "Boogaloo", // 235
    "Bossanova", // 236
    "Cha-Cha", // 237
    "Charanga", // 238
    "Compas", // 239
    "Cubano", // 240
    "Cumbia", // 241
    "Descarga", // 242
    "Forró", // 243
    "Guaguancó", // 244
    "Guajira", // 245
    "Guaracha", // 246
    "MPB", // 247
    "Mambo", // 248
    "Mariachi", // 249
    "Merengue", // 250
    "Norteño", // 251
    "Nueva Cancion", // 252
    "Pachanga", // 253
    "Porro", // 254
    "Ranchera", // 255
    "Reggaeton", // 256
    "Rumba", // 257
    "Salsa", // 258
    "Samba", // 259
    "Son", // 260
    "Son Montuno", // 261
    "Tango", // 262
    "Tejano", // 263
    "Vallenato", // 264
    "Audiobook", // 265
    "Comedy", // 266
    "Dialogue", // 267
    "Education", // 268
    "Field Recording", // 269
    "Interview", // 270
    "Monolog", // 271
    "Poetry", // 272
    "Political", // 273
    "Promotional", // 274
    "Radioplay", // 275
    "Religious", // 276
    "Spoken Word", // 277
    "Ballad", // 278
    "Bollywood", // 279
    "Bubblegum", // 280
    "Chanson", // 281
    "City Pop", // 282
    "Europop", // 283
    "Indie Pop", // 284
    "J-pop", // 285
    "K-pop", // 286
    "Kayōkyoku", // 287
    "Light Music", // 288
    "Music Hall", // 289
    "Novelty", // 290
    "Parody", // 291
    "Schlager", // 292
    "Vocal", // 293
    "Calypso", // 294
    "Dancehall", // 295
    "Dub", // 296
    "Lovers Rock", // 297
    "Ragga", // 298
    "Reggae", // 299
    "Reggae-Pop", // 300
    "Rocksteady", // 301
    "Roots Reggae", // 302
    "Ska", // 303
    "Soca", // 304
    "AOR", // 305
    "Acid Rock", // 306
    "Acoustic", // 307
    "Alternative Rock", // 308
    "Arena Rock", // 309
    "Art Rock", // 310
    "Atmospheric Black Metal", // 311
    "Avantgarde", // 312
    "Beat", // 313
    "Black Metal", // 314
    "Blues Rock", // 315
    "Brit Pop", // 316
    "Classic Rock", // 317
    "Coldwave", // 318
    "Country Rock", // 319
    "Crust", // 320
    "Death Metal", // 321
    "Deathcore", // 322
    "Deathrock", // 323
    "Depressive Black Metal", // 324
    "Doo Wop", // 325
    "Doom Metal", // 326
    "Dream Pop", // 327
    "Emo", // 328
    "Ethereal", // 329
    "Experimental", // 330
    "Folk Metal", // 331
    "Folk Rock", // 332
    "Funeral Doom Metal", // 333
    "Funk Metal", // 334
    "Garage Rock", // 335
    "Glam", // 336
    "Goregrind", // 337
    "Goth Rock", // 338
    "Gothic Metal", // 339
    "Grindcore", // 340
    "Grunge", // 341
    "Hard Rock", // 342
    "Hardcore", // 343
    "Heavy Metal", // 344
    "Indie Rock", // 345
    "Industrial", // 346
    "Krautrock", // 347
    "Lo-Fi", // 348
    "Lounge", // 349
    "Math Rock", // 350
    "Melodic Death Metal", // 351
    "Melodic Hardcore", // 352
    "Metalcore", // 353
    "Mod", // 354
    "Neofolk", // 355
    "New Wave", // 356
    "No Wave", // 357
    "Noise", // 358
    "Noisecore", // 359
    "Nu Metal", // 360
    "Oi", // 361
    "Parody", // 362
    "Pop Punk", // 363
    "Pop Rock", // 364
    "Pornogrind", // 365
    "Post Rock", // 366
    "Post-Hardcore", // 367
    "Post-Metal", // 368
    "Post-Punk", // 369
    "Power Metal", // 370
    "Power Pop", // 371
    "Power Violence", // 372
    "Prog Rock", // 373
    "Progressive Metal", // 374
    "Psychedelic Rock", // 375
    "Psychobilly", // 376
    "Pub Rock", // 377
    "Punk", // 378
    "Rock & Roll", // 379
    "Rockabilly", // 380
    "Shoegaze", // 381
    "Ska", // 382
    "Sludge Metal", // 383
    "Soft Rock", // 384
    "Southern Rock", // 385
    "Space Rock", // 386
    "Speed Metal", // 387
    "Stoner Rock", // 388
    "Surf", // 389
    "Symphonic Rock", // 390
    "Technical Death Metal", // 391
    "Thrash", // 392
    "Twist", // 393
    "Viking Metal", // 394
    "Yé-Yé", // 395
    "Musical", // 396
    "Score", // 397
    "Soundtrack", // 398
    "Theme", // 399
];

/// Returns the top-level Discogs parent genre label for class index `0..400`.
pub fn discogs_parent_genre(idx: u16) -> Option<&'static str> {
    match idx {
        0..=11 => Some("Blues"),
        12..=14 => Some("Brass & Military"),
        15..=17 => Some("Children's"),
        18..=30 => Some("Classical"),
        31..=136 => Some("Electronic"),
        137..=163 => Some("Folk & Country"),
        164..=178 => Some("Funk & Soul"),
        179..=204 => Some("Hip Hop"),
        205..=229 => Some("Jazz"),
        230..=264 => Some("Latin"),
        265..=277 => Some("Spoken Word"),
        278..=293 => Some("Pop"),
        294..=304 => Some("Reggae"),
        305..=395 => Some("Rock"),
        396..=399 => Some("Soundtrack"),
        _ => None,
    }
}

/// Returns a clean user-facing style label for Discogs-400 class `idx`, falling back to
/// [`discogs_parent_genre`] for generic, awkward, or spoken-word classes.
pub fn discogs_display_label(idx: u16) -> Option<&'static str> {
    let style = *DISCOGS_400_STYLES.get(usize::from(idx))?;
    if (265..=277).contains(&idx)
        || matches!(
            style,
            "Abstract"
                | "Experimental"
                | "Leftfield"
                | "Field Recording"
                | "Noise"
                | "Noisecore"
                | "Novelty"
                | "Parody"
                | "Pornogrind"
        )
    {
        return discogs_parent_genre(idx);
    }
    Some(style)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_exact_400_entries_and_valid_representative_labels() {
        assert_eq!(DISCOGS_400_STYLES.len(), 400);
        for idx in 0..400u16 {
            assert!(discogs_parent_genre(idx).is_some(), "missing parent for {idx}");
            assert!(discogs_display_label(idx).is_some(), "missing label for {idx}");
        }
        assert_eq!(discogs_parent_genre(400), None);
        assert_eq!(discogs_display_label(400), None);

        for idx in 15..=17u16 {
            assert_eq!(discogs_parent_genre(idx), Some("Children's"));
        }
        assert_eq!(discogs_display_label(16), Some("Nursery Rhymes"));
        assert_eq!(discogs_parent_genre(27), Some("Classical"));
        assert_eq!(discogs_display_label(27), Some("Opera"));
        assert_eq!(discogs_parent_genre(269), Some("Spoken Word"));
        assert_eq!(discogs_display_label(269), Some("Spoken Word"));
        assert_eq!(discogs_parent_genre(289), Some("Pop"));
        assert_eq!(discogs_display_label(289), Some("Music Hall"));
        for idx in 396..=399u16 {
            assert_eq!(discogs_parent_genre(idx), Some("Soundtrack"));
        }
        assert_eq!(discogs_display_label(396), Some("Musical"));

        assert_eq!(discogs_display_label(35), Some("Ambient"));
        assert_eq!(discogs_display_label(133), Some("Trip Hop"));
        assert_eq!(discogs_display_label(212), Some("Cool Jazz"));
        assert_eq!(discogs_parent_genre(212), Some("Jazz"));
        assert_eq!(discogs_display_label(345), Some("Indie Rock"));

        // Awkward/generic classes fall back cleanly to parent genre.
        assert_eq!(discogs_display_label(31), Some("Electronic"));
        assert_eq!(discogs_display_label(70), Some("Electronic"));
        assert_eq!(discogs_display_label(103), Some("Electronic"));
        assert_eq!(discogs_display_label(290), Some("Pop"));
        assert_eq!(discogs_display_label(365), Some("Rock"));
    }
}

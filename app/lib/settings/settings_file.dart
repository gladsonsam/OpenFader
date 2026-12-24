/// Where the settings and presets of this device are kept.
library;

export 'settings_file_none.dart' if (dart.library.io) 'settings_file_io.dart';

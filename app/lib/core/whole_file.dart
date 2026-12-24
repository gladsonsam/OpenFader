import 'dart:io';

/// Two saves of the same file at the same time each have their own part.
int _parts = 0;

/// Puts [bytes] in the place of [file]. A crash or a full disk leaves the
/// file as it was, never a part of the new one.
Future<void> writeWhole(File file, List<int> bytes) async {
  final part = File('${file.path}.$pid-${_parts++}.part');
  try {
    await part.writeAsBytes(bytes, flush: true);
    for (var tries = 0; ; tries++) {
      try {
        await part.rename(file.path);
        return;
      } on FileSystemException {
        // Windows refuses while another program, such as a virus scanner, has
        // the file open.
        if (!Platform.isWindows || tries == 5) rethrow;
        await Future<void>.delayed(const Duration(milliseconds: 40));
      }
    }
  } catch (_) {
    try {
      await part.delete();
    } on FileSystemException {
      // It was never made.
    }
    rethrow;
  }
}

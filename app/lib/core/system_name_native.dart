import 'dart:io';

/// The system and its version. The name of a Linux kernel can be anybody's own
/// text, so only its numbers are taken.
String systemName() {
  final version = Platform.operatingSystemVersion;
  final told = Platform.isLinux
      ? RegExp(r'\d+(\.\d+)+').stringMatch(version) ?? ''
      : version;
  return '${Platform.operatingSystem} $told'.trim();
}

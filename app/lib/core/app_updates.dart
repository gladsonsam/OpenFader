import 'package:flutter/foundation.dart';

const releasesPage = 'https://github.com/gladsonsam/OpenFader/releases/latest';

/// New versions of this app, on the device it runs on.
abstract class AppUpdates extends ChangeNotifier {
  /// What is known now, in a few words.
  String get status;

  /// What [act] does now.
  String get action;

  /// While it looks or downloads, nothing can be chosen.
  bool get working;

  /// A checked download that only waits to be installed.
  bool get ready;

  Future<void> act();
}

/// The file of a release that this device can install.
class ReleaseFile {
  const ReleaseFile(this.version, this.name, this.url, this.size, this.sha256);

  final String version, name, sha256;
  final Uri url;
  final int size;

  static const _largest = 300 * 1024 * 1024;

  /// Reads the answer of GitHub to a question for the latest release. Null when
  /// it is not newer than [current].
  static ReleaseFile? newer(
    Object? release,
    String current,
    String Function(String version) fileName,
  ) {
    if (release case {'tag_name': final String tag, 'assets': final List files}
        when tag.startsWith('v') && _isNewer(tag.substring(1), current)) {
      final version = tag.substring(1), name = fileName(version);
      for (final file in files) {
        if (file
            case {
              'name': final String found,
              'size': final int size,
              'digest': final String digest,
              'browser_download_url': final String url,
            }
            when found == name && size <= _largest) {
          if (digest.startsWith('sha256:') && url.startsWith('https://')) {
            final sum = digest.substring('sha256:'.length).toLowerCase();
            return ReleaseFile(version, name, Uri.parse(url), size, sum);
          }
        }
      }
      throw const FormatException('The release has no file for this device.');
    }
    return null;
  }

  static bool _isNewer(String version, String current) {
    final a = _numbers(version), b = _numbers(current);
    if (a == null || b == null) return false;
    for (var i = 0; i < 3; i++) {
      if (a[i] != b[i]) return a[i] > b[i];
    }
    return false;
  }

  static List<int>? _numbers(String version) {
    final match = RegExp(r'^(\d{1,9})\.(\d{1,9})\.(\d{1,9})$')
        .firstMatch(version);
    return match?.groups([1, 2, 3]).map((n) => int.parse(n!)).toList();
  }
}

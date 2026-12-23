import 'package:path_provider/path_provider.dart';

Future<String>? _found;

/// The folder this app keeps its own files in. The device is asked once, and
/// again only after it had no answer.
Future<String> supportFolder() => _found ??= _find();

Future<String> _find() async {
  try {
    return (await getApplicationSupportDirectory()).path;
  } catch (_) {
    _found = null;
    rethrow;
  }
}

import 'package:flutter/foundation.dart' show defaultTargetPlatform;

/// The kind of device that the browser runs on.
String systemName() => 'browser on ${defaultTargetPlatform.name}';

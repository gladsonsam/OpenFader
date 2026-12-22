import 'dart:async';

import 'package:flutter/services.dart';

/// One short tick under the finger. The system setting decides if it is felt.
void hapticTick() => unawaited(HapticFeedback.selectionClick());

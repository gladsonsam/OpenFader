import '../osc.dart';
import 'client.dart';

extension XairProcessing on XairProbe {
  Future<void> processingPass() async {
    await check('Processing coverage', () async {
      throw Blocked('No processing checks written yet');
    });
  }
}

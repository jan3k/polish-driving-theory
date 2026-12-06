/* Optional native macOS decoder for verifying MP4 playback with AVFoundation.
 */
#import <AVFoundation/AVFoundation.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>
#include <math.h>

int main(int argc, char **argv) {
  @autoreleasepool {
    if (argc != 3)
      return 2;
    const double firstMediaPTS = strtod(argv[2], NULL);
    NSURL *url =
        [NSURL fileURLWithPath:[NSString stringWithUTF8String:argv[1]]];
    AVURLAsset *asset =
        [AVURLAsset URLAssetWithURL:url
                            options:@{
                              AVURLAssetPreferPreciseDurationAndTimingKey : @YES
                            }];
    AVAssetTrack *track =
        [asset tracksWithMediaType:AVMediaTypeVideo].firstObject;
    if (!track)
      return 3;
    NSError *error = nil;
    AVAssetReader *reader = [AVAssetReader assetReaderWithAsset:asset
                                                          error:&error];
    NSDictionary *format = @{
      (id)kCVPixelBufferPixelFormatTypeKey :
          @(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange)
    };
    AVAssetReaderTrackOutput *output =
        [AVAssetReaderTrackOutput assetReaderTrackOutputWithTrack:track
                                                   outputSettings:format];
    output.alwaysCopiesSampleData = NO;
    if (![reader canAddOutput:output])
      return 4;
    [reader addOutput:output];
    if (![reader startReading])
      return 4;
    CMSampleBufferRef last = NULL;
    int count = 0;
    int leadingCoverFrames = 0;
    double start = 0, end = 0;
    while (true) {
      CMSampleBufferRef current = [output copyNextSampleBuffer];
      if (!current)
        break;
      double pts =
          CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(current));
      double dt = CMTimeGetSeconds(CMSampleBufferGetDuration(current));
      if (pts + 0.0005 < firstMediaPTS) {
        // AVFoundation shows a cover frame at zero when an edit list delays
        // the first encoded video sample (common when the WMV contains audio).
        leadingCoverFrames++;
        CFRelease(current);
        continue;
      }
      if (!CMSampleBufferGetImageBuffer(current)) {
        CFRelease(current);
        continue;
      }
      if (!count)
        start = pts;
      end = pts + (isfinite(dt) ? dt : 0);
      if (last)
        CFRelease(last);
      last = current;
      count++;
    }
    if (!last || reader.status != AVAssetReaderStatusCompleted) {
      fprintf(stderr, "%s\n",
              reader.error.localizedDescription.UTF8String
                  ?: "Incomplete AVFoundation decode");
      return 5;
    }
    CVPixelBufferRef pix = CMSampleBufferGetImageBuffer(last);
    if (!pix || CVPixelBufferLockBaseAddress(
                    pix, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess)
      return 6;
    size_t width = CVPixelBufferGetWidthOfPlane(pix, 0),
           height = CVPixelBufferGetHeightOfPlane(pix, 0);
    size_t stride = CVPixelBufferGetBytesPerRowOfPlane(pix, 0);
    unsigned char *luma = CVPixelBufferGetBaseAddressOfPlane(pix, 0);
    if (!luma || !width || !height) {
      CVPixelBufferUnlockBaseAddress(pix, kCVPixelBufferLock_ReadOnly);
      CFRelease(last);
      return 6;
    }
    unsigned char sample[768];
    for (size_t y = 0; y < 24; y++)
      for (size_t x = 0; x < 32; x++) {
        size_t x0 = x * width / 32, x1 = (x + 1) * width / 32,
               y0 = y * height / 24, y1 = (y + 1) * height / 24;
        x1 = MAX(x1, x0 + 1);
        y1 = MAX(y1, y0 + 1);
        double sum = 0;
        for (size_t row = y0; row < y1; row++)
          for (size_t col = x0; col < x1; col++)
            sum += luma[row * stride + col];
        double mean = sum / ((y1 - y0) * (x1 - x0));
        sample[y * 32 + x] = (unsigned char)lrint(
            fmin(255, fmax(0, (mean - 16.) * 255. / 219.)));
      }
    CVPixelBufferUnlockBaseAddress(pix, kCVPixelBufferLock_ReadOnly);
    CFRelease(last);
    NSString *encoded = [[NSData dataWithBytes:sample length:768]
        base64EncodedStringWithOptions:0];
    NSDictionary *result = @{
      @"frames" : @(count),
      @"leading_cover_frames" : @(leadingCoverFrames),
      @"first_pts" : @(start),
      @"last_end" : @(end),
      @"duration" : @(end - start),
      @"width" : @(width),
      @"height" : @(height),
      @"last" : encoded
    };
    NSData *data = [NSJSONSerialization dataWithJSONObject:result
                                                   options:0
                                                     error:&error];
    if (!data)
      return 7;
    fwrite(data.bytes, 1, data.length, stdout);
  }
  return 0;
}

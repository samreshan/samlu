#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <ImageIO/ImageIO.h>
#import <QuickLookThumbnailing/QuickLookThumbnailing.h>

/* Pictures through ImageIO, the reader Finder and Preview use: HEIC, AVIF,
 * TIFF, GIF and the rest, whatever the file's extension claims, turned the
 * way the camera was held. */

/* A picture with more pixels than this is refused rather than decoded. */
static const double kMaxPixels = 400e6;

static CGImageSourceRef open_picture(const char *path, size_t *index, NSDictionary **properties) {
    if (path == NULL) return NULL;
    CFURLRef url = CFURLCreateFromFileSystemRepresentation(NULL, (const UInt8 *)path, (CFIndex)strlen(path), false);
    if (url == NULL) return NULL;
    CGImageSourceRef source = CGImageSourceCreateWithURL(url, (__bridge CFDictionaryRef)@{(id)kCGImageSourceShouldCache : @NO});
    CFRelease(url);
    if (source == NULL) return NULL;
    if (CGImageSourceGetCount(source) == 0) {
        CFRelease(source);
        return NULL;
    }
    *index = 0;
    if (@available(macOS 10.14, *)) *index = CGImageSourceGetPrimaryImageIndex(source);
    *properties = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(source, *index, NULL));
    return source;
}

/* 1 is upright; 5 to 8 are on their side. */
static int orientation_of(NSDictionary *properties) {
    NSNumber *value = properties[(id)kCGImagePropertyOrientation];
    return value ? value.intValue : 1;
}

/* Whether a reader that ignores the camera's orientation sees it wrongly. */
bool samlu_picture_is_turned(const char *path) {
    @autoreleasepool {
        size_t index = 0;
        NSDictionary *properties = nil;
        CGImageSourceRef source = open_picture(path, &index, &properties);
        if (source == NULL) return false;
        CFRelease(source);
        return orientation_of(properties) > 1;
    }
}

/* Encodes `image`, which it releases, into a malloc'd buffer. */
static bool write_image(CGImageRef image, bool opaque, uint8_t **bytes, size_t *length, bool *is_png) {
    /* Redrawn as plain 8-bit sRGB: wide-gamut, 16-bit and CMYK pictures
     * then look the same to every reader. */
    CGImageAlphaInfo alpha = CGImageGetAlphaInfo(image);
    bool clear = !opaque && alpha != kCGImageAlphaNone && alpha != kCGImageAlphaNoneSkipLast &&
                 alpha != kCGImageAlphaNoneSkipFirst;
    size_t out_w = CGImageGetWidth(image), out_h = CGImageGetHeight(image);
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGBitmapInfo layout = clear ? (CGBitmapInfo)kCGImageAlphaPremultipliedLast : (CGBitmapInfo)kCGImageAlphaNoneSkipLast;
    CGContextRef context = CGBitmapContextCreate(NULL, out_w, out_h, 8, 0, space, layout);
    CGColorSpaceRelease(space);
    if (context == NULL) {
        CGImageRelease(image);
        return false;
    }
    CGRect rect = CGRectMake(0, 0, out_w, out_h);
    if (!clear) {
        CGContextSetRGBFillColor(context, 1, 1, 1, 1);
        CGContextFillRect(context, rect);
    }
    CGContextDrawImage(context, rect, image);
    CGImageRelease(image);
    CGImageRef drawn = CGBitmapContextCreateImage(context);
    CGContextRelease(context);
    if (drawn == NULL) return false;

    bool png = opaque || clear;
    NSMutableData *data = [NSMutableData data];
    CGImageDestinationRef destination = CGImageDestinationCreateWithData(
        (__bridge CFMutableDataRef)data, png ? CFSTR("public.png") : CFSTR("public.jpeg"), 1, NULL);
    bool written = false;
    if (destination != NULL) {
        NSDictionary *quality = @{(id)kCGImageDestinationLossyCompressionQuality : @0.82};
        CGImageDestinationAddImage(destination, drawn, (__bridge CFDictionaryRef)quality);
        written = CGImageDestinationFinalize(destination);
        CFRelease(destination);
    }
    CGImageRelease(drawn);
    if (!written || data.length == 0) return false;
    uint8_t *copy = malloc(data.length);
    if (copy == NULL) return false;
    memcpy(copy, data.bytes, data.length);
    *bytes = copy;
    *length = data.length;
    *is_png = png;
    return true;
}

/* The picture at `path`, upright, at most `edge` pixels on its longer side,
 * encoded into a malloc'd buffer the caller frees with samlu_picture_free.
 * `opaque` puts it on white, as a model or a photo viewer would show it, and
 * always gives a PNG; otherwise transparency is kept (PNG) and pictures
 * without any are JPEG. `width` and `height` get the full size. */
bool samlu_picture_read(const char *path, int32_t edge, bool opaque, uint8_t **bytes, size_t *length, bool *is_png,
                        int32_t *width, int32_t *height) {
    @autoreleasepool {
        size_t index = 0;
        NSDictionary *properties = nil;
        CGImageSourceRef source = open_picture(path, &index, &properties);
        if (source == NULL) return false;
        double w = [properties[(id)kCGImagePropertyPixelWidth] doubleValue];
        double h = [properties[(id)kCGImagePropertyPixelHeight] doubleValue];
        if (w < 1 || h < 1 || w * h > kMaxPixels) {
            CFRelease(source);
            return false;
        }
        bool sideways = orientation_of(properties) >= 5;
        *width = (int32_t)(sideways ? h : w);
        *height = (int32_t)(sideways ? w : h);
        NSDictionary *options = @{
            (id)kCGImageSourceCreateThumbnailFromImageAlways : @YES,
            (id)kCGImageSourceCreateThumbnailWithTransform : @YES,
            (id)kCGImageSourceThumbnailMaxPixelSize : @(edge),
            (id)kCGImageSourceShouldCache : @NO,
        };
        CGImageRef image = CGImageSourceCreateThumbnailAtIndex(source, index, (__bridge CFDictionaryRef)options);
        CFRelease(source);
        if (image == NULL) return false;
        return write_image(image, opaque, bytes, length, is_png);
    }
}

/* What Finder shows for a file that is not a picture: a document's first
 * page, a film's frame. Quick Look makes it in its own process. False when it
 * only has an icon to offer, or takes too long. Never call on the main
 * thread: it waits. */
bool samlu_document_read(const char *path, int32_t edge, uint8_t **bytes, size_t *length, bool *is_png) {
    @autoreleasepool {
        if (path == NULL) return false;
        NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
        if (url == nil) return false;
        QLThumbnailGenerationRequest *request = [[QLThumbnailGenerationRequest alloc]
              initWithFileAtURL:url
                           size:CGSizeMake(edge / 2.0, edge / 2.0)
                          scale:2.0
            representationTypes:QLThumbnailGenerationRequestRepresentationTypeThumbnail];
        __block CGImageRef image = NULL;
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        QLThumbnailGenerator *generator = QLThumbnailGenerator.sharedGenerator;
        [generator generateBestRepresentationForRequest:request
                                      completionHandler:^(QLThumbnailRepresentation *made, NSError *error) {
                                        (void)error;
                                        if (made != nil) image = CGImageRetain(made.CGImage);
                                        dispatch_semaphore_signal(done);
                                      }];
        if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 4 * NSEC_PER_SEC)) != 0) {
            /* The handler still runs, with an error, and may set `image`:
             * leaving it alone is safe, reading it here would not be. */
            [generator cancelRequest:request];
            return false;
        }
        return image != NULL && write_image(image, false, bytes, length, is_png);
    }
}

void samlu_picture_free(uint8_t *bytes) { free(bytes); }

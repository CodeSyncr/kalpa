// fetchjson.m: the same tool in Objective-C, through Foundation's classes:
// NSURLSession, NSJSONSerialization, NSString, NSArray, NSDictionary.
#import <Foundation/Foundation.h>

int main(int argc, char **argv)
{
	@autoreleasepool {
		NSString *arg = argc > 1 ? @(argv[1]) : @"http://127.0.0.1:8080/repos.json";
		NSURL *url = [NSURL URLWithString:arg];
		dispatch_semaphore_t done = dispatch_semaphore_create(0);
		__block int status = 1;
		NSURLSessionDataTask *task = [NSURLSession.sharedSession dataTaskWithURL:url
			completionHandler:^(NSData *data, NSURLResponse *response, NSError *error) {
			if (error) {
				fprintf(stderr, "fetchjson: %s\n", error.localizedDescription.UTF8String);
			} else {
				NSHTTPURLResponse *http = (NSHTTPURLResponse *)response;
				NSArray *repos = [NSJSONSerialization JSONObjectWithData:data options:0 error:&error];
				NSArray *sorted = [repos sortedArrayUsingDescriptors:@[[NSSortDescriptor sortDescriptorWithKey:@"stars" ascending:NO]]];
				printf("HTTP %ld, %s, %lu bytes, %lu repos\n", (long)http.statusCode,
					[http valueForHTTPHeaderField:@"Content-Type"].UTF8String,
					(unsigned long)data.length, (unsigned long)repos.count);
				for (NSDictionary *r in sorted)
					printf("%s: %ld stars, updated %s, tags %s\n", [r[@"name"] UTF8String],
						[r[@"stars"] longValue], [[r[@"updated"] substringToIndex:10] UTF8String],
						[[r[@"tags"] componentsJoinedByString:@", "] UTF8String]);
				status = 0;
			}
			dispatch_semaphore_signal(done);
		}];
		[task resume];
		dispatch_semaphore_wait(done, DISPATCH_TIME_FOREVER);
		return status;
	}
}
